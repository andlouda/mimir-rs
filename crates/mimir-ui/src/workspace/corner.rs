//! The corner of the strip in the window: the mark and the name of Mimir
//! over the sidebar, and the way to put the sidebar away and bring it back
//! with the pointer (`docs/SPEC.md`, "Fensterleiste und Tabs der Agenten",
//! "Die Ecke"). What the corner is and how it looks is in `crate::corner`;
//! here it gets its place, its width and its handlers.
//!
//! - **With the sidebar** the corner is as wide as the sidebar is at that
//!   moment, so that it follows the edge the user drags, and no wider than
//!   what leaves the tabs their least room.
//! - **Without it** the corner is the mark alone, and a click on it brings
//!   the sidebar back. Behind it stand which Mimir this is and, while
//!   somebody waits, the lamp of the sidebar as a number.
//! - **One way for the sidebar.** The control, the mark, Ctrl+Shift+B and
//!   the tools `show_sidebar` and `hide_sidebar` all end in
//!   `Workspace::set_sidebar_shown`; whether the sidebar is shown is kept
//!   with the layout, as it was.
//! - **The keyboard never comes here.** A press on the control, the mark or
//!   the lamp leaves it where it is; the lamp leads to the inbox the way
//!   the lamp of the sidebar does.
//! - **The corner is part of the bar of the window** where Mimir draws it:
//!   a press on its free part goes on to the strip, which moves the window.
//!   The control, the mark without the sidebar and the lamp keep their
//!   press.

use gpui::{
    div, prelude::*, px, rgb, AnyElement, ClickEvent, Context, Div, MouseButton, MouseDownEvent,
    Stateful, Window,
};

use super::Workspace;
use crate::corner::{self, Identity};
use crate::sidebar;
use crate::theme;
use crate::triggers;
use crate::window_bar::Framing;

/// What the strip is given for its corner.
pub(super) struct Corner {
    /// What stands there, from the left.
    pub(super) parts: Vec<AnyElement>,
    /// How much of the strip it takes, in measures of the default text
    /// size.
    pub(super) taken: f32,
}

impl Workspace {
    /// The corner of the strip, for this picture. `rest`: what the strip
    /// keeps beside the corner and the tabs (the room before the first tab
    /// and what stands at its end), in measures of the default text size.
    pub(super) fn corner(
        &mut self,
        framing: &Framing,
        rest: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Corner {
        let scale = theme::scale(window);
        let row = theme::raster(theme::ROW_HEIGHT, scale);
        let square = f32::from(row);
        let logo = corner::logo_side(square, window.scale_factor());
        let identity = Identity::of(framing);
        if !self.sidebar_shown {
            // The lamp counts what the lamp of the sidebar counts.
            let waiting = sidebar::waiting_count(self.sidebar.read(cx).overview());
            let mark = Self::toggles_sidebar(corner::folded(row, logo), cx);
            let beside = theme::m(corner::BESIDE);
            let plates = corner::plates(&identity, true).map(|plates| plates.ml(beside));
            let lamp = corner::lamp(waiting).map(|lamp| {
                lamp.ml(beside).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, window, cx| {
                        // The inbox gets the keyboard, not the window, and
                        // the window does not move with the press.
                        window.prevent_default();
                        cx.stop_propagation();
                        if event.click_count <= 1 {
                            this.corner_lamp_clicked(window, cx);
                        }
                    }),
                )
            });
            let mut parts = vec![mark.into_any_element()];
            parts.extend(plates.map(|plates| plates.into_any_element()));
            parts.extend(lamp.map(|lamp| lamp.into_any_element()));
            return Corner {
                parts,
                taken: corner::folded_width(square / scale, &identity, waiting),
            };
        }
        // As wide as the sidebar under it, and no wider than what leaves
        // the tabs their least room: a lamp is never behind the corner.
        let across = f32::from(window.viewport_size().width);
        let spare = across - (rest + corner::TABS_LEAST) * scale;
        let width = corner::width(self.sidebar.read(cx).width(), spare, square);
        let named = corner::shows_word(width / scale, logo / scale, &identity);
        let pad = theme::m(theme::PAD);
        let plates = corner::plates(&identity, false).map(|plates| plates.ml(pad));
        let whole = div()
            .debug_selector(|| "corner".into())
            .w(px(width))
            .h_full()
            .flex_none()
            .overflow_hidden()
            .flex()
            .items_center()
            .pl(pad)
            // The edge of the sidebar, drawn on to the top of the window.
            .border_r_1()
            .border_color(rgb(theme::LINE))
            .child(corner::mark(logo))
            .children(named.then(corner::word))
            .children(plates)
            // What is left between them and the control takes hold of the
            // window, where Mimir draws its bar.
            .child(div().flex_1())
            .child(Self::toggles_sidebar(corner::toggle(), cx));
        Corner {
            parts: vec![whole.into_any_element()],
            taken: width / scale,
        }
    }

    /// Puts on a control what makes it the control of the sidebar: it acts
    /// when the button is let go on it, as the controls of the window at
    /// the other end of the strip do.
    fn toggles_sidebar(control: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        control
            // The press is the control's: the window does not move with
            // it, and the keyboard stays where it is.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                if event.standard_click() && event.click_count() <= 1 {
                    this.corner_toggles(window, cx);
                }
            }))
    }

    /// The control of the corner was clicked, or its mark while the
    /// sidebar is put away: the sidebar goes or comes back, the way of
    /// Ctrl+Shift+B.
    fn corner_toggles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shows = !self.sidebar_shown;
        let _ = triggers::corner_sidebar(shows);
        self.set_sidebar_shown(shows, window, cx);
    }

    /// A click on the lamp in the corner: the inbox, as from the lamp of
    /// the sidebar.
    fn corner_lamp_clicked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = triggers::corner_lamp();
        self.show_inbox(window, cx);
    }

    /// The sidebar went or came back: the tabs are built anew from what the
    /// sidebar was told last, a tab for every pane while it is away
    /// ([`Workspace::tell_tabs`]).
    pub(super) fn tabs_follow_the_sidebar(&mut self, cx: &mut Context<Self>) {
        let overview = self.sidebar.read(cx).overview().clone();
        self.tell_tabs(&overview, cx);
    }
}
