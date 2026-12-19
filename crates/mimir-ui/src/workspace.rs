//! The workspace of a window: terminal panes in splits, wired to the core.
//!
//! The core owns the programs. The workspace asks it for panes, hands it
//! what the user types and pastes, and shows what its events report.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    actions, div, prelude::*, px, rgb, AnyElement, App, Context, Entity, EventEmitter, FocusHandle,
    Focusable, KeyBinding, MouseButton, Subscription, Window,
};
use mimir_proto::{Event, PaneId, Request, Response};
use mimir_term::{Terminal, TerminalOptions};
use rust_i18n::t;

use crate::client::CoreClient;
use crate::split::{Axis, Edge, Node, SplitTree};
use crate::terminal::{self, TerminalView, TerminalViewEvent};

actions!(
    workspace,
    [
        /// Opens a pane to the right of the active one.
        SplitRight,
        /// Opens a pane below the active one.
        SplitDown,
        /// Ends the program of the active pane and closes the pane.
        ClosePane,
    ]
);

const KEY_CONTEXT: &str = "Workspace";
/// The size a pane is asked for before it has been laid out.
const FIRST_COLUMNS: u16 = 80;
const FIRST_ROWS: u16 = 24;
// Colours become a theme with the settings.
const DIVIDER: u32 = 0x2a2e38;
const HEADER_ACTIVE: u32 = 0x1f2430;
const HEADER_INACTIVE: u32 = 0x14171e;
const HEADER_TEXT_ACTIVE: u32 = 0xd0d4dc;
const HEADER_TEXT_INACTIVE: u32 = 0x7a808c;
const NOTICE_BACKGROUND: u32 = 0x40181c;
const NOTICE_TEXT: u32 = 0xf0d0d0;
const HEADER_HEIGHT: f32 = 22.;

/// Registers the key bindings of the workspace and of its panes.
pub fn init(cx: &mut App) {
    terminal::init(cx);
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-d", SplitRight, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-e", SplitDown, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-w", ClosePane, Some(KEY_CONTEXT)),
    ]);
}

/// What the workspace tells its window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceEvent {
    /// The last pane is gone.
    Empty,
}

struct Pane {
    view: Entity<TerminalView>,
    /// The title the program set.
    title: Option<String>,
    _subscriptions: [Subscription; 2],
}

pub struct Workspace {
    client: Rc<dyn CoreClient>,
    panes: HashMap<PaneId, Pane>,
    tree: SplitTree<PaneId>,
    /// The pane that has or last had the keyboard.
    active: Option<PaneId>,
    /// Where panes go that the core has answered for but not announced yet.
    placements: HashMap<PaneId, (PaneId, Edge)>,
    /// Something went wrong that the user has to know about.
    notice: Option<String>,
    focus_handle: FocusHandle,
}

impl EventEmitter<WorkspaceEvent> for Workspace {}

impl Workspace {
    /// A workspace that asks the core for its first pane right away.
    pub fn new(client: Rc<dyn CoreClient>, cx: &mut Context<Self>) -> Self {
        let mut workspace = Self {
            client,
            panes: HashMap::new(),
            tree: SplitTree::new(),
            active: None,
            placements: HashMap::new(),
            notice: None,
            focus_handle: cx.focus_handle(),
        };
        workspace.open_pane(None, cx);
        workspace
    }

    pub fn tree(&self) -> &SplitTree<PaneId> {
        &self.tree
    }

    pub fn active_pane(&self) -> Option<PaneId> {
        self.active
    }

    pub fn pane_view(&self, pane: PaneId) -> Option<&Entity<TerminalView>> {
        self.panes.get(&pane).map(|pane| &pane.view)
    }

    pub fn pane_title(&self, pane: PaneId) -> Option<&str> {
        self.panes.get(&pane)?.title.as_deref()
    }

    /// What went wrong last; it stays until the user clicks it away.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Tells the user about something that went wrong.
    pub fn show_notice(&mut self, notice: String, cx: &mut Context<Self>) {
        self.notice = Some(notice);
        cx.notify();
    }

    /// Takes an event of the core.
    pub fn handle_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::PaneOpened {
                pane,
                columns,
                rows,
            } => self.add_pane(pane, columns, rows, window, cx),
            Event::Output { pane, bytes } => {
                if let Some(pane) = self.panes.get(&pane) {
                    pane.view.update(cx, |view, cx| view.feed(&bytes, cx));
                }
            }
            Event::Resized {
                pane,
                columns,
                rows,
            } => {
                if let Some(pane) = self.panes.get(&pane) {
                    pane.view
                        .update(cx, |view, cx| view.resize_grid(columns, rows, cx));
                }
            }
            Event::Title { pane, title } => {
                if let Some(pane) = self.panes.get_mut(&pane) {
                    pane.title = title;
                    cx.notify();
                }
            }
            // Neither a sound nor a flash yet.
            Event::Bell { .. } => {}
            Event::PaneExited { pane, .. } => {
                // A pane whose program has ended has nothing left to do.
                if self.panes.contains_key(&pane) {
                    drop(self.client.send(Request::ClosePane { pane }));
                }
            }
            Event::PaneClosed { pane } => self.remove_pane(pane, window, cx),
        }
    }

    /// Asks the core for a pane; `placement` is the pane it goes next to
    /// and on which side.
    fn open_pane(&mut self, placement: Option<(PaneId, Edge)>, cx: &mut Context<Self>) {
        let response = self.client.send(Request::OpenPane {
            command: None,
            directory: None,
            columns: FIRST_COLUMNS,
            rows: FIRST_ROWS,
        });
        cx.spawn(async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| match response {
                Response::PaneOpened { pane } => this.place(pane, placement, cx),
                Response::Error { message, .. } => {
                    this.notice = Some(t!("notice.open_failed", reason = message).into_owned());
                    cx.notify();
                }
                _ => {}
            });
        })
        .detach();
    }

    /// Notes where a pane belongs. The core announces a pane on another
    /// path than it answers the request, so the pane may be there already.
    fn place(&mut self, pane: PaneId, placement: Option<(PaneId, Edge)>, cx: &mut Context<Self>) {
        let Some((neighbour, edge)) = placement else {
            return;
        };
        if self.tree.contains(pane) {
            self.tree.move_to(pane, neighbour, edge);
            cx.notify();
        } else {
            self.placements.insert(pane, (neighbour, edge));
        }
    }

    fn add_pane(
        &mut self,
        id: PaneId,
        columns: u16,
        rows: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panes.contains_key(&id) {
            return;
        }
        // The same settings as the grid in the core, so that both hold the
        // same rows.
        let terminal =
            Terminal::with_options(columns.into(), rows.into(), TerminalOptions::default());
        let view = cx.new(|cx| TerminalView::new(terminal, cx));
        let events = cx.subscribe(&view, move |this, _, event: &TerminalViewEvent, cx| {
            this.handle_pane_event(id, event, cx)
        });
        let focus = cx.on_focus_in(&view.focus_handle(cx), window, move |this, _, cx| {
            if this.active != Some(id) {
                this.active = Some(id);
                cx.notify();
            }
        });
        self.panes.insert(
            id,
            Pane {
                view,
                title: None,
                _subscriptions: [events, focus],
            },
        );

        let placement = self
            .placements
            .remove(&id)
            .filter(|(neighbour, _)| self.tree.contains(*neighbour))
            .or_else(|| {
                let beside = self.active.filter(|active| self.tree.contains(*active));
                beside
                    .or_else(|| self.tree.panes().last().copied())
                    .map(|neighbour| (neighbour, Edge::Right))
            });
        match placement {
            Some((neighbour, edge)) => self.tree.insert(id, Some(neighbour), edge),
            None => self.tree.insert(id, None, Edge::Right),
        };
        self.activate(id, window, cx);
    }

    fn remove_pane(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        if self.panes.remove(&id).is_none() {
            return;
        }
        let next = [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom]
            .into_iter()
            .find_map(|edge| self.tree.neighbour(id, edge));
        self.tree.remove(id);
        self.placements.remove(&id);
        self.placements.retain(|_, (neighbour, _)| *neighbour != id);
        if self.active == Some(id) {
            self.active = None;
            if let Some(next) = next.or_else(|| self.tree.panes().first().copied()) {
                self.activate(next, window, cx);
            }
        }
        if self.tree.root().is_none() {
            cx.emit(WorkspaceEvent::Empty);
        }
        cx.notify();
    }

    /// Gives a pane the keyboard.
    fn activate(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.panes.get(&id) {
            self.active = Some(id);
            pane.view.focus_handle(cx).focus(window, cx);
            cx.notify();
        }
    }

    /// Takes what a pane asks for and hands it to the core.
    fn handle_pane_event(
        &mut self,
        pane: PaneId,
        event: &TerminalViewEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            TerminalViewEvent::Input(bytes) => {
                drop(self.client.send(Request::Input {
                    pane,
                    bytes: bytes.clone(),
                }));
            }
            TerminalViewEvent::Resize {
                columns,
                rows,
                cell_width,
                cell_height,
            } => {
                drop(self.client.send(Request::Resize {
                    pane,
                    columns: *columns,
                    rows: *rows,
                    cell_width: *cell_width,
                    cell_height: *cell_height,
                }));
            }
            TerminalViewEvent::OutputIncomplete => {
                self.notice = Some(t!("notice.output_incomplete").into_owned());
                cx.notify();
            }
            TerminalViewEvent::Paste { text, confirmed } => {
                let response = self.client.send(Request::Paste {
                    pane,
                    text: text.clone(),
                    confirmed: *confirmed,
                });
                let text = text.clone();
                cx.spawn(async move |this, cx| {
                    let response = response.await;
                    let _ = this.update(cx, |this, cx| match response {
                        Response::PasteNeedsConfirmation => {
                            if let Some(pane) = this.panes.get(&pane) {
                                pane.view.update(cx, |view, cx| view.ask_to_paste(text, cx));
                            }
                        }
                        Response::Error { message, .. } => {
                            this.notice =
                                Some(t!("notice.paste_failed", reason = message).into_owned());
                            cx.notify();
                        }
                        _ => {}
                    });
                })
                .detach();
            }
        }
    }

    fn split_right(&mut self, _: &SplitRight, _window: &mut Window, cx: &mut Context<Self>) {
        let placement = self.active.map(|active| (active, Edge::Right));
        self.open_pane(placement, cx);
    }

    fn split_down(&mut self, _: &SplitDown, _window: &mut Window, cx: &mut Context<Self>) {
        let placement = self.active.map(|active| (active, Edge::Bottom));
        self.open_pane(placement, cx);
    }

    fn close_active(&mut self, _: &ClosePane, _window: &mut Window, _cx: &mut Context<Self>) {
        if let Some(pane) = self.active {
            drop(self.client.send(Request::ClosePane { pane }));
        }
    }

    fn render_node(&self, node: &Node<PaneId>) -> AnyElement {
        match node {
            Node::Pane(id) => match self.panes.get(id) {
                Some(pane) => self.render_pane(*id, pane),
                None => div().into_any_element(),
            },
            Node::Split {
                axis,
                children,
                shares,
            } => {
                // The gap lets the background through as the divider.
                let split = div().size_full().flex().gap(px(1.));
                let mut split = match axis {
                    Axis::Row => split.flex_row(),
                    Axis::Column => split.flex_col(),
                };
                for (child, share) in children.iter().zip(shares) {
                    split = split.child(
                        div()
                            .flex_basis(px(0.))
                            .flex_grow(*share)
                            .flex_shrink(1.)
                            .min_w_0()
                            .min_h_0()
                            .overflow_hidden()
                            .child(self.render_node(child)),
                    );
                }
                split.into_any_element()
            }
        }
    }

    fn render_pane(&self, id: PaneId, pane: &Pane) -> AnyElement {
        let active = self.active == Some(id);
        let (background, text) = if active {
            (HEADER_ACTIVE, HEADER_TEXT_ACTIVE)
        } else {
            (HEADER_INACTIVE, HEADER_TEXT_INACTIVE)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(HEADER_HEIGHT))
                    .flex_shrink_0()
                    .px_2()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .bg(rgb(background))
                    .text_color(rgb(text))
                    .text_size(px(12.))
                    .child(pane.title.clone().unwrap_or_default()),
            )
            .child(div().flex_1().min_h_0().child(pane.view.clone()))
            .into_any_element()
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panes = match self.tree.root() {
            Some(root) => self.render_node(root),
            None => div().into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::split_right))
            .on_action(cx.listener(Self::split_down))
            .on_action(cx.listener(Self::close_active))
            .bg(rgb(DIVIDER))
            .child(div().flex_1().min_h_0().child(panes))
            .children(self.notice.clone().map(|notice| {
                div()
                    .debug_selector(|| "notice".into())
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .bg(rgb(NOTICE_BACKGROUND))
                    .text_color(rgb(NOTICE_TEXT))
                    .text_size(px(12.))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.notice = None;
                            cx.notify();
                        }),
                    )
                    .child(notice)
            }))
    }
}
