//! The strip at the top of the window: the tabs of the agents, and the bar
//! of the window where Mimir draws it (`docs/SPEC.md`, "Fensterleiste und
//! Tabs der Agenten").
//!
//! ```text
//! | (m) Mimir       ◧ | 1 ○ name  2 [● name]  3 ✓ name  +4 | room | ▁ □ × |
//!   the corner, as      the tabs (`crate::agent_tabs`),      to take  the
//!   wide as the         over the panes alone                 hold of  window
//!   sidebar under it
//! ```
//!
//! The strip is there once the program said how its window is framed
//! ([`Workspace::frame_window`]); a workspace nobody told has none, so that
//! what was measured in a window before the strip is measured as before.
//!
//! - **The corner** stands first, over the sidebar: the mark and the name
//!   of Mimir, which Mimir this is, and the control that puts the sidebar
//!   away (`corner`, [`Workspace::corner`]). The tabs have what it leaves.
//! - **The tabs** are built from what the sidebar is told, row for row
//!   ([`Workspace::tell_tabs`]), and laid out for the width the window has
//!   ([`agent_tabs::plan`]). A click gives the pane the keyboard the way a
//!   line of the sidebar does; a slot that showed another tab a moment ago
//!   takes none ([`Strip::stood`]).
//! - **The bar of the window**, where the window system leaves it to Mimir
//!   ([`Frame::Own`]): the free part of the strip takes hold of the window,
//!   a double click there maximises it, the right button shows the window
//!   system's menu, the controls stand at the end, and the edges of a
//!   window that floats take the pointer to resize it
//!   ([`Workspace::window_edges`]). Under the system's bar the strip shows
//!   the tabs and nothing of this.
//! - **The keyboard never comes here.** Every press on the strip leaves
//!   it where it is; the two keys that walk the tabs are the window's.
//! - **Nothing an AI client can do**: the window itself has no tool
//!   (`triggers::Reason::WindowFrame`); a tab does what `focus_pane` does.

use std::rc::Rc;
use std::time::Instant;

use gpui::{
    div, prelude::*, px, rgb, AnyElement, ClickEvent, Context, MouseButton, MouseDownEvent,
    MouseMoveEvent, ResizeEdge, Window,
};
use mimir_proto::PaneId;
use rust_i18n::t;

use super::Workspace;
use crate::agent_tabs::{self, AgentTab, NextAgent, PreviousAgent};
use crate::settings_page::WindowBarShown;
use crate::sidebar::Overview;
use crate::tags;
use crate::theme;
use crate::triggers;
use crate::window_bar::{
    self, CloseAsk, Control, Frame, Framing, Gesture, OfTheWindow, WindowActs, WindowBar,
    WindowSystem, GRIP,
};

/// Between the corner and the first tab, and between the last thing in the
/// strip and the right edge of a window whose bar the system draws.
const STRIP_PAD: f32 = theme::PAD;
/// The room before the controls that always takes hold of the window,
/// however many tabs there are.
const DRAG_ROOM: f32 = 48.;
/// How wide a control of the window is: as wide as a row is high, like a
/// button in the header of a pane.
const CONTROL: f32 = theme::ROW_HEIGHT;

/// What the workspace keeps for the strip.
pub(super) struct Strip {
    /// How the window is framed, as the program said; `None` until then,
    /// and the strip is not there.
    framing: Option<Framing>,
    /// The tabs, in the order of the sidebar.
    tabs: Vec<AgentTab>,
    /// Which tab stood in which slot at the last picture, and since when.
    slots: Vec<(PaneId, Instant)>,
    /// How wide a slot was at the last picture.
    slot_width: f32,
    /// The left button went down on the free part of the strip and has not
    /// come up: the next move of the pointer takes the window along.
    held: bool,
    /// What does to the window what the strip asks.
    acts: Rc<dyn WindowActs>,
    /// What is asked before the window closes.
    close_ask: Option<CloseAsk>,
}

impl Default for Strip {
    fn default() -> Self {
        Self {
            framing: None,
            tabs: Vec::new(),
            slots: Vec::new(),
            slot_width: 0.,
            held: false,
            acts: Rc::new(OfTheWindow),
            close_ask: None,
        }
    }
}

impl Strip {
    /// Notes which tabs stand in the slots from this picture on. A slot
    /// keeps its time while it shows the tab it showed. Where the number
    /// of slots changed their width, every slot is another place and
    /// starts anew; the user's own resizing of the window does not count.
    fn stand(&mut self, shown: &[PaneId], width: f32, now: Instant) {
        let moved = self.slots.len() != shown.len() && (self.slot_width - width).abs() > 0.5;
        let slots = shown
            .iter()
            .enumerate()
            .map(|(slot, pane)| match self.slots.get(slot) {
                Some((before, since)) if before == pane && !moved => (*pane, *since),
                _ => (*pane, now),
            })
            .collect();
        self.slots = slots;
        self.slot_width = width;
    }

    /// Whether this slot has shown this tab long enough to take a click.
    fn stood(&self, slot: usize, pane: PaneId, now: Instant) -> bool {
        self.slots.get(slot).is_some_and(|(there, since)| {
            *there == pane && now.saturating_duration_since(*since) >= agent_tabs::SLOT_REST
        })
    }
}

impl Workspace {
    /// Says how the window of this workspace is framed: the strip is there
    /// from now on. The program says it once, before the first picture.
    pub fn frame_window(&mut self, framing: Framing, window: &mut Window, cx: &mut Context<Self>) {
        if self.strip.framing.is_none() {
            // The window system may change its mind about the bar while
            // the window stands: the strip and the page Settings follow.
            cx.observe_window_appearance(window, |this, window, cx| {
                this.tell_window_bar(window, cx);
                cx.notify();
            })
            .detach();
        }
        self.strip.framing = Some(framing);
        // The corner of the strip shows the mark and the name of Mimir
        // from now on: the first row of the sidebar leaves them to it.
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_brand_above(true, cx));
        self.tell_window_bar(window, cx);
        cx.notify();
    }

    /// What is asked before the window closes, for the control of the
    /// strip: the very thing the program hands to
    /// `Window::on_window_should_close`.
    pub fn ask_before_the_window_closes(&mut self, ask: CloseAsk) {
        self.strip.close_ask = Some(ask);
    }

    /// Who does to the window what the strip asks; the window itself
    /// unless a test says otherwise.
    pub fn set_window_acts(&mut self, acts: Rc<dyn WindowActs>) {
        self.strip.acts = acts;
    }

    /// The tabs of the strip, in their order.
    pub fn agent_tabs(&self) -> &[AgentTab] {
        &self.strip.tabs
    }

    /// The panes whose tabs had a slot at the last picture, slot by slot.
    pub fn agent_tabs_shown(&self) -> Vec<PaneId> {
        self.strip.slots.iter().map(|(pane, _)| *pane).collect()
    }

    /// Who draws the bar of the window, as chosen; `None` while nobody said
    /// how the window is framed.
    pub fn window_bar(&self) -> Option<WindowBar> {
        self.strip.framing.as_ref().map(|framing| framing.choice)
    }

    /// Builds the tabs from what the sidebar is told: a tab for every row
    /// with an agent, in the order of the rows. While the sidebar is put
    /// away, a tab for every row: a pane without an agent would stand
    /// nowhere then once it is minimised or lies behind a zoomed one, and
    /// with it the marks that say what an AI may do in it (`docs/SPEC.md`,
    /// "Die Ecke"). Every pane and not only those out of sight, so that no
    /// tab comes or goes with what the user does to another pane.
    pub(super) fn tell_tabs(&mut self, overview: &Overview, cx: &mut Context<Self>) {
        let every_pane = !self.sidebar_shown;
        let tabs: Vec<AgentTab> = agent_tabs::rows_in_order(overview)
            .into_iter()
            .filter(|row| every_pane || row.agent.is_some())
            .map(|row| {
                let host = self.pane_hosts.get(&row.pane).cloned();
                // No hook told the state: it was read from the session file.
                let guessed = self
                    .agents
                    .get(&row.pane)
                    .is_some_and(|agent| !agent.from_hooks);
                AgentTab::of(row, host, guessed, self.active == Some(row.pane))
            })
            .collect();
        if self.strip.tabs != tabs {
            self.strip.tabs = tabs;
            cx.notify();
        }
    }

    /// Whether the window paints its whole ground: where it would show
    /// what lies behind it otherwise (`window_bar::ground_needed`).
    pub(super) fn paints_ground(&self, window: &Window) -> bool {
        self.strip.framing.as_ref().is_some_and(|framing| {
            window_bar::ground_needed(framing.system, window.window_decorations())
        })
    }

    /// Ctrl+Shift+Page Down: the pane of the next tab.
    pub(super) fn next_agent(
        &mut self,
        _: &NextAgent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_agent(true, window, cx);
    }

    /// Ctrl+Shift+Page Up: the pane of the tab before.
    pub(super) fn previous_agent(
        &mut self,
        _: &PreviousAgent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_agent(false, window, cx);
    }

    /// Gives the keyboard to the pane of the tab after or before the one of
    /// the active pane, round and round, whether it has a slot or not; from
    /// a pane without a tab to the first or the last.
    fn step_agent(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let panes: Vec<PaneId> = self.strip.tabs.iter().map(|tab| tab.row.pane).collect();
        let count = panes.len();
        if count == 0 {
            return;
        }
        let at = self
            .active
            .and_then(|active| panes.iter().position(|pane| *pane == active));
        let next = match (at, forward) {
            (Some(at), true) => (at + 1) % count,
            (Some(at), false) => (at + count - 1) % count,
            (None, true) => 0,
            (None, false) => count - 1,
        };
        self.go_to_pane(panes[next], window, cx);
    }

    /// A click on the tab in this slot: its pane gets the keyboard, and a
    /// minimised one comes back, as from its line in the sidebar. Not if
    /// another tab stood there a moment ago.
    fn tab_clicked(
        &mut self,
        slot: usize,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = cx.background_executor().now();
        if !self.strip.stood(slot, pane, now) {
            return;
        }
        let _ = triggers::agent_tab();
        self.go_to_pane(pane, window, cx);
    }

    /// A click on the count of the tabs without a slot: the inbox where one
    /// of them waits, as from the lamp of the sidebar; the overview of the
    /// agents otherwise.
    fn more_clicked(&mut self, waits: bool, window: &mut Window, cx: &mut Context<Self>) {
        let _ = triggers::agent_tabs_more(waits);
        if waits {
            self.show_inbox(window, cx);
        } else {
            self.show_overview_again(window, cx);
        }
    }

    /// A control of the window was clicked.
    fn window_control(&mut self, control: Control, window: &mut Window, cx: &mut Context<Self>) {
        let _ = triggers::window_control(control);
        match control {
            Control::Minimise => self.strip.acts.minimise(window),
            Control::Maximise | Control::Restore => self.strip.acts.zoom(window),
            Control::LeaveFullscreen => self.strip.acts.leave_fullscreen(window),
            Control::Close => self.close_window(window, cx),
        }
    }

    /// Closes the window the way the window system's own control does: what
    /// the program asks before that is asked, and on its yes the window
    /// goes. Once this handler is done: what is asked reads the workspace.
    pub fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ask = self.strip.close_ask.clone();
        window.defer(cx, move |window, cx| {
            window_bar::close(ask.as_ref(), window, cx);
        });
    }

    /// The user chose who draws the bar of the window: the window system is
    /// asked at once, and the choice is kept. Where it cannot be kept, the
    /// user hears that it ends with this run.
    pub(super) fn choose_window_bar(
        &mut self,
        choice: WindowBar,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(framing) = &mut self.strip.framing else {
            return;
        };
        if framing.choice == choice {
            return;
        }
        framing.choice = choice;
        let wanted = window_bar::wanted(choice, framing.system, framing.software);
        let kept = match &self.text_size_entries {
            Some(entries) => entries
                .save_window_bar(choice)
                .map_err(|error| error.to_string()),
            // The words the choice of what panes run in has for the same.
            None => Err(t!("notice.runtime_no_place").into_owned()),
        };
        if let Err(reason) = kept {
            self.notice = Some(t!("notice.window_bar_not_kept", reason = reason).into_owned());
        }
        window.request_decorations(wanted);
        self.tell_window_bar(window, cx);
        cx.notify();
    }

    /// Tells the page Settings who draws the bar of the window, and why.
    pub(super) fn tell_window_bar(&self, window: &Window, cx: &mut Context<Self>) {
        let (Some(framing), Some((page, _))) = (&self.strip.framing, &self.settings) else {
            return;
        };
        let shown = WindowBarShown {
            choice: framing.choice,
            holds: window_bar::holds(
                framing.choice,
                framing.system,
                framing.software,
                window.window_decorations(),
            ),
            software_on_wayland: framing.system == WindowSystem::Wayland && framing.software,
        };
        page.update(cx, |page, cx| page.set_window_bar(shown, cx));
    }

    /// The strip, for the top of the window; nothing while nobody said how
    /// the window is framed.
    pub(super) fn window_strip(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let framing = self.strip.framing.clone()?;
        let frame = Frame::of(window);
        let scale = theme::scale(window);
        let controls = frame.controls();
        let at_the_end = if frame.is_own() {
            DRAG_ROOM + controls.len() as f32 * CONTROL
        } else {
            STRIP_PAD
        };
        // The corner stands first, over the sidebar. It says which Mimir
        // this is, whoever draws the bar of the window, and it never gives
        // way to a tab.
        let corner = self.corner(&framing, STRIP_PAD + at_the_end, window, cx);
        // What the tabs have of the width of the window, in measures of
        // the default text size.
        let across = f32::from(window.viewport_size().width) / scale;
        let room = across - corner.taken - STRIP_PAD - at_the_end;
        let plan = agent_tabs::plan(&self.strip.tabs, room);
        let shown: Vec<AgentTab> = plan
            .shown
            .iter()
            .map(|place| self.strip.tabs[*place].clone())
            .collect();
        let panes: Vec<PaneId> = shown.iter().map(|tab| tab.row.pane).collect();
        self.strip
            .stand(&panes, plan.width, cx.background_executor().now());

        let tabs = if self.strip.tabs.is_empty() {
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .ml(theme::m(STRIP_PAD))
                .flex()
                .items_center()
                .child(agent_tabs::empty_line())
        } else {
            let mut row = div()
                .debug_selector(|| "agent-tabs".into())
                .flex_1()
                .min_w_0()
                .h_full()
                .ml(theme::m(STRIP_PAD))
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(theme::m(agent_tabs::TAB_GAP));
            for (slot, tab) in shown.iter().enumerate() {
                let pane = tab.row.pane;
                row = row.child(
                    agent_tabs::tab(tab, plan.width)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                // The pane gets the keyboard, not the window.
                                window.prevent_default();
                                cx.stop_propagation();
                                this.tab_clicked(slot, pane, window, cx);
                            }),
                        )
                        // A tab closes nothing and shows no menu: the other
                        // buttons end here.
                        .on_mouse_down(MouseButton::Middle, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_mouse_down(MouseButton::Right, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        }),
                );
            }
            if plan.counts() {
                let waits = plan.hidden.waiting > 0;
                row = row.child(agent_tabs::more(plan.hidden).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        if event.click_count <= 1 {
                            this.more_clicked(waits, window, cx);
                        }
                    }),
                ));
            }
            row
        };

        let drag_room = frame.is_own().then(|| {
            div()
                .debug_selector(|| "window-drag-room".into())
                .flex_none()
                .w(theme::m(DRAG_ROOM))
                .h_full()
        });
        let controls: Vec<AnyElement> = controls
            .into_iter()
            .map(|control| self.control(control, cx))
            .collect();
        // Drawn in software the strip has no ground of its own, like the
        // sidebar: every painted area costs time at each key press.
        let fills = cx
            .try_global::<crate::terminal::Drawing>()
            .is_none_or(|drawing| drawing.fill_background);

        let strip = div()
            .id("agent-strip")
            .debug_selector(|| "agent-strip".into())
            .h(theme::raster(theme::ROW_HEIGHT, scale))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .when(!frame.is_own(), |strip| strip.pr(theme::m(STRIP_PAD)))
            .border_b_1()
            .border_color(rgb(theme::LINE))
            .font_family(theme::MONO_FONT)
            .text_size(theme::m(theme::TEXT_SIZE))
            .line_height(theme::m(theme::TEXT_LINE))
            .text_color(rgb(theme::TEXT))
            .when(fills, |strip| strip.bg(rgb(theme::SURFACE)))
            // No press on the strip takes the keyboard from where it is,
            // under the system's bar either.
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .when(frame.is_own(), |strip| {
                strip
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, _| {
                            // The keyboard stays where it is.
                            window.prevent_default();
                            if event.click_count >= 2 {
                                this.strip.held = false;
                                if frame.zooms() {
                                    let _ = triggers::window_gesture(Gesture::Zoom);
                                    this.strip.acts.zoom(window);
                                }
                            } else {
                                this.strip.held = true;
                            }
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.strip.held = false),
                    )
                    .on_mouse_down_out(cx.listener(|this, _, _, _| this.strip.held = false))
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, _| {
                        if !this.strip.held {
                            return;
                        }
                        // Taken back first: the window system may keep
                        // the release of the button to itself.
                        this.strip.held = false;
                        if event.pressed_button == Some(MouseButton::Left) {
                            let _ = triggers::window_gesture(Gesture::Move);
                            this.strip.acts.start_move(window);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, _| {
                            window.prevent_default();
                            if frame.has_menu() {
                                let _ = triggers::window_gesture(Gesture::Menu);
                                this.strip.acts.show_menu(event.position, window);
                            }
                        }),
                    )
            })
            .children(corner.parts)
            .child(tabs)
            .children(drag_room)
            .children(controls);
        Some(strip.into_any_element())
    }

    /// A control of the window: its sign in a square as wide as the strip
    /// is high, muted, raised under the pointer, with its words on hover.
    /// It acts when the button is let go on it, as the controls of every
    /// window do, and never turns red: closing is no failure.
    fn control(&self, control: Control, cx: &mut Context<Self>) -> AnyElement {
        let words = match control {
            Control::Minimise => t!("window_bar.minimise"),
            Control::Maximise => t!("window_bar.maximise"),
            Control::Restore => t!("window_bar.restore"),
            Control::LeaveFullscreen => t!("window_bar.leave_fullscreen"),
            Control::Close => t!("window_bar.close"),
        };
        div()
            .id(control.selector())
            .debug_selector(move || control.selector().to_owned())
            .w(theme::m(CONTROL))
            .h_full()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .text_color(rgb(theme::TEXT_MUTED))
            .cursor_pointer()
            .hover(|style| {
                style
                    .bg(rgb(theme::SURFACE_RAISED))
                    .text_color(rgb(theme::TEXT))
            })
            // The press is the control's: the window does not move with
            // it, and the keyboard stays where it is.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.standard_click() && event.click_count() <= 1 {
                    this.window_control(control, window, cx);
                }
            }))
            .child(control.sign())
            .tooltip(tags::hover(vec![words.into_owned()]))
            .into_any_element()
    }

    /// What lies over the edges of a window whose bar Mimir draws: a
    /// hairline along every edge that is free, and inside it the room that
    /// takes the pointer to resize the window. Nothing for a window that is
    /// maximised or fills the screen, and nothing under the system's bar.
    /// They come last in the window, over everything else.
    pub(super) fn window_edges(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.strip.framing.is_none() {
            return Vec::new();
        }
        let frame = Frame::of(window);
        let grips = frame.grips();
        let line = || div().absolute().bg(rgb(theme::LINE));
        let hair = px(theme::GAP);
        let lines = grips.iter().filter_map(|edge| {
            let drawn = match edge {
                ResizeEdge::Top => line().top_0().left_0().right_0().h(hair),
                ResizeEdge::Bottom => line().bottom_0().left_0().right_0().h(hair),
                ResizeEdge::Left => line().left_0().top_0().bottom_0().w(hair),
                ResizeEdge::Right => line().right_0().top_0().bottom_0().w(hair),
                _ => return None,
            };
            let name = edge_name(*edge);
            Some(
                drawn
                    .debug_selector(move || format!("window-frame-{name}"))
                    .into_any_element(),
            )
        });
        let (along, corner) = (px(GRIP), px(2. * GRIP));
        let takes = grips.iter().map(|edge| {
            let edge = *edge;
            let grip = div().absolute().occlude();
            let grip = match edge {
                ResizeEdge::Top => grip
                    .top_0()
                    .left(corner)
                    .right(corner)
                    .h(along)
                    .cursor_ns_resize(),
                ResizeEdge::Bottom => grip
                    .bottom_0()
                    .left(corner)
                    .right(corner)
                    .h(along)
                    .cursor_ns_resize(),
                ResizeEdge::Left => grip
                    .left_0()
                    .top(corner)
                    .bottom(corner)
                    .w(along)
                    .cursor_ew_resize(),
                ResizeEdge::Right => grip
                    .right_0()
                    .top(corner)
                    .bottom(corner)
                    .w(along)
                    .cursor_ew_resize(),
                ResizeEdge::TopLeft => grip.top_0().left_0().size(corner).cursor_nwse_resize(),
                ResizeEdge::TopRight => grip.top_0().right_0().size(corner).cursor_nesw_resize(),
                ResizeEdge::BottomLeft => {
                    grip.bottom_0().left_0().size(corner).cursor_nesw_resize()
                }
                ResizeEdge::BottomRight => {
                    grip.bottom_0().right_0().size(corner).cursor_nwse_resize()
                }
            };
            let name = edge_name(edge);
            grip.debug_selector(move || format!("window-grip-{name}"))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        // The edge is the window's: nothing under it is
                        // pressed, and the keyboard stays where it is.
                        window.prevent_default();
                        cx.stop_propagation();
                        let _ = triggers::window_gesture(Gesture::Resize);
                        this.strip.acts.start_resize(edge, window);
                    }),
                )
                .into_any_element()
        });
        lines.chain(takes).collect()
    }
}

/// The name of an edge or a corner of the window, for tests.
fn edge_name(edge: ResizeEdge) -> &'static str {
    match edge {
        ResizeEdge::Top => "top",
        ResizeEdge::TopRight => "top-right",
        ResizeEdge::Right => "right",
        ResizeEdge::BottomRight => "bottom-right",
        ResizeEdge::Bottom => "bottom",
        ResizeEdge::BottomLeft => "bottom-left",
        ResizeEdge::Left => "left",
        ResizeEdge::TopLeft => "top-left",
    }
}
