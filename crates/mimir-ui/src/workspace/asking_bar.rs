//! The bar at the bottom that asks before an AI is given more
//! (`docs/SPEC.md`, "Aufheben braucht eine Bestätigung"), as the page "AI",
//! the panes (`confirm_lift`) and the settings presets (`presets`) put it
//! before the user. What is asked and what follows is theirs; how it stands
//! there and when its yes counts is the same for all of them, and is here:
//!
//! - The safe answer stands first, is always there and never waits.
//! - A yes is a click and no key. It is there only while no question of an
//!   AI client stands and once the last line of the text was in view, as
//!   with the questions of clients (`access::Reach`): what the bar names and
//!   the user has not seen is not confirmed. In the place of the yes the bar
//!   says what is missing.
//! - From then on it has to stand for [`ANSWER_REST`] in the active window.
//!
//! The bar takes [`question_room`] of the window at most. Its text scrolls
//! in what the answers below it leave. These take the same room whether the
//! yes is there or not: seen in the built program, the end of a text was in
//! view for the one frame without the yes, and the yes that came with it
//! pushed it out again, unread and confirmable.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    canvas, div, prelude::*, px, rgb, Context, Div, MouseButton, MouseDownEvent, ScrollHandle,
    Window,
};
use rust_i18n::t;

use super::access::question_room;
use super::access::Reach;
use super::Workspace;
use crate::answer_rest::{Standing, ANSWER_REST};
use crate::theme;

/// The least width of the words on how to answer, beside the buttons.
const HOW_WIDTH: f32 = 220.;

/// How far the user has got with one bar. A new bar begins with a new one.
#[derive(Default)]
pub(super) struct Looked {
    /// Since when it has stood before the user with its last line seen.
    standing: Cell<Standing>,
    reach: Rc<Cell<Reach>>,
    scroll: ScrollHandle,
}

impl Looked {
    /// Whether the last line of the text was in view.
    pub(super) fn end_seen(&self) -> bool {
        self.reach.get().end_seen
    }

    /// What the bar has rested does not count any more.
    pub(super) fn rests_anew(&self) {
        self.standing.set(Standing::default());
    }

    /// It stands before the user at `now`. `true` the first time.
    fn stands(&self, now: Instant) -> bool {
        let mut standing = self.standing.get();
        let first = standing.seen(now);
        self.standing.set(standing);
        first
    }

    fn has_rested(&self, now: Instant) -> bool {
        self.standing.get().takes_yes(now)
    }
}

/// The names of the parts of a bar, for tests. A line of the list has the
/// one for lines and its number.
pub(super) struct Names {
    pub(super) bar: &'static str,
    pub(super) text: &'static str,
    pub(super) line: &'static str,
    pub(super) no: &'static str,
    pub(super) yes: &'static str,
}

/// What a bar says, and what its answers do.
pub(super) struct Asking {
    /// Its number among the bars.
    pub(super) id: u64,
    pub(super) names: Names,
    pub(super) asks: String,
    /// Each on a line of its own, where the one yes is for several things.
    pub(super) entries: Vec<String>,
    /// What stands after them.
    pub(super) then: Option<String>,
    pub(super) no: String,
    pub(super) yes: String,
    /// Takes the click on one of the two. A yes asks
    /// [`Workspace::takes_yes_now`] itself.
    pub(super) answer: fn(&mut Workspace, bool, &mut Context<Workspace>),
}

impl Workspace {
    /// Whether a click on the yes of a bar counts at this moment. A click got
    /// here: the user is at this window, whatever the desktop says of it.
    /// Where the bar was never drawn in the active window, the first try
    /// starts its time.
    pub(super) fn takes_yes_now(&self, looked: &Looked, cx: &mut Context<Self>) -> bool {
        // Not while a question of a client stands: one at a time, and that
        // one first. One the user has hidden asks nothing for now.
        if self.question_asks() || !looked.end_seen() {
            return false;
        }
        let now = cx.background_executor().now();
        if looked.stands(now) {
            self.draw_when_the_yes_counts(cx);
            return false;
        }
        looked.has_rested(now)
    }

    /// Draws the bar anew once its yes counts: until then it is pale.
    fn draw_when_the_yes_counts(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ANSWER_REST).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// The bar, drawn.
    pub(super) fn asking_bar(
        &self,
        asking: Asking,
        looked: &Looked,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Asking {
            id,
            names,
            asks,
            entries,
            then,
            no,
            yes,
            answer,
        } = asking;
        let now = cx.background_executor().now();
        let free = !self.question_asks();
        let offered = free && looked.end_seen();
        if window.is_window_active() && offered && looked.stands(now) {
            self.draw_when_the_yes_counts(cx);
        }
        let counts = offered && looked.has_rested(now);
        let button = |name: &'static str, label: String, is_yes: bool| {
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
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window: &mut Window, cx| {
                        // The keyboard stays where the user has it.
                        window.prevent_default();
                        answer(this, is_yes, cx)
                    }),
                )
        };
        let keep = button(names.no, no, false);
        let confirm = if offered {
            button(names.yes, yes, true)
                .when(!counts, |button| button.opacity(0.5))
                .into_any_element()
        } else {
            // Its room, and nothing to see or to click.
            let room = div().flex_none().px(theme::m(theme::PAD)).border_1();
            room.invisible().child(yes).into_any_element()
        };
        let how = if free {
            // The words that will stand here once the yes does keep their room.
            let by_click = div().child(t!("lift.by_click").into_owned());
            let read_on = div().absolute().top_0().left_0().w_full();
            div()
                .relative()
                .child(by_click.when(!offered, |words| words.invisible()))
                .when(!offered, |how| {
                    how.child(read_on.child(t!("lift.read_to_end").into_owned()))
                })
        } else {
            div().child(t!("lift.question_first").into_owned())
        };
        let line = names.line;
        let text = div()
            .id((names.text, id))
            .debug_selector(move || names.text.into())
            .min_h_0()
            .flex_shrink(1.)
            .overflow_y_scroll()
            .track_scroll(&looked.scroll)
            .child(
                div()
                    .debug_selector(move || format!("{}-whole", names.text))
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(asks)
                    .children(entries.into_iter().enumerate().map(|(index, entry)| {
                        div()
                            .debug_selector(move || format!("{line}-{index}"))
                            .pl(theme::m(theme::INDENT))
                            .child(entry)
                    }))
                    .children(then),
            );
        // Once the text is laid out in this frame: whether its end is in view.
        let (scroll, seen) = (looked.scroll.clone(), looked.reach.clone());
        let this = cx.entity().downgrade();
        let measure = canvas(
            move |_, window, cx| {
                let before = seen.get();
                let after = before.after(scroll.max_offset().y, -scroll.offset().y);
                if after != before {
                    seen.set(after);
                    window.defer(cx, move |_, cx| {
                        let _ = this.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0();
        // The buttons go below the words where these would be left too narrow
        // a column: many short lines would take the room of the text.
        let answers = div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_start()
            .gap(theme::m(theme::PAD))
            .child(div().flex_1().min_w(theme::m(HOW_WIDTH)).child(how))
            .child(keep)
            .child(confirm);
        div()
            .debug_selector(move || names.bar.into())
            .flex_shrink_0()
            .max_h(question_room(window) - px(1.))
            .flex()
            .flex_col()
            .gap(theme::m(theme::PAD_SMALL))
            .px(theme::m(theme::PAD))
            .py(theme::m(theme::PAD_SMALL))
            .border_t_1()
            .border_color(rgb(theme::LINE))
            .bg(rgb(theme::SURFACE_RAISED))
            .text_color(rgb(theme::TEXT))
            .font_family(theme::PROSE_FONT)
            .text_size(theme::m(theme::PROSE_SIZE))
            .line_height(theme::m(theme::PROSE_LINE))
            .child(text)
            .child(answers)
            // Behind the text: it is measured when the text is. Not under the
            // question of a client, which can push this bar out of the window.
            .when(free, |bar| bar.child(measure))
    }
}
