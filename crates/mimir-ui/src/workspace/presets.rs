//! Applying a settings preset, the window's side (docs/SPEC.md,
//! "Einstellungsvorlagen", "Anwenden"): what the page "Settings" asks goes to
//! the owner of the gate, and the one question before anything opens stands as
//! a bar at the bottom, with every opening on a line of its own.
//!
//! The bar follows the rules of the one in `confirm_lift`, and there is never
//! more than one of the two: the safe answer stands first and never waits; a
//! yes is a click and no key, counts only once the bar has rested and while no
//! question of an AI client stands, and the bar goes with its time as a no. A
//! list can be longer than the bar, so its yes also waits until the last line
//! was in view, as with the questions of clients (`access::Reach`).
//!
//! The gate holds the list, not this window: the ticket names every opening,
//! and what is taken away while the bar stands voids it there.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{canvas, div, prelude::*, px, rgb, Context, Div, MouseButton, ScrollHandle, Window};
use mimir_core::access::{AnswerWay, AskedAbout, PresetNarrowed, PresetNext, PresetOpened, Void};
use rust_i18n::t;

use super::access::Reach;
use super::confirm_lift::LIFT_PATIENCE;
use super::{Workspace, WorkspaceEvent, QUESTION_SHARE};
use crate::answer_rest::{Standing, ANSWER_REST};
use crate::preset_view;
use crate::settings_page::PresetRequest;
use crate::theme;

/// The question that stands.
pub(super) struct PresetQuestion {
    /// Its number among the bars, and its ticket at the gate.
    id: u64,
    /// What the preset is called.
    name: String,
    about: AskedAbout,
    /// Since when it has stood before the user with its last line in view.
    standing: Cell<Standing>,
    reach: Rc<Cell<Reach>>,
    scroll: ScrollHandle,
}

impl Workspace {
    /// The page asks something of the gate: passed on to its owner. A question
    /// from before is about something else by now.
    pub(super) fn ask_preset(&mut self, request: &PresetRequest, cx: &mut Context<Self>) {
        self.drop_preset_question(cx);
        cx.emit(WorkspaceEvent::Preset(request.clone()));
    }

    /// What came of the click on "Apply": said on the page, and asked where
    /// something opens.
    pub fn preset_narrowed(&mut self, narrowed: PresetNarrowed, cx: &mut Context<Self>) {
        self.say_of_presets(preset_view::narrowed_text(&narrowed), cx);
        if let PresetNext::Ask(about) = narrowed.next {
            self.ask_to_open(about, cx);
        }
    }

    /// What came of the yes, and why nothing did.
    pub fn preset_opened(
        &mut self,
        opened: &PresetOpened,
        why: Option<&Void>,
        cx: &mut Context<Self>,
    ) {
        self.say_of_presets(preset_view::opened_text(opened, why), cx);
    }

    /// Says what came of something about presets: on the page where it is
    /// open, and as a notice where the user has left it.
    pub fn say_of_presets(&mut self, lines: Vec<String>, cx: &mut Context<Self>) {
        match &self.settings {
            Some((page, _)) => {
                page.update(cx, |page, cx| page.say_of_presets(lines, cx));
            }
            None if lines.is_empty() => {}
            None => self.show_notice(lines.join(" "), cx),
        }
    }

    fn ask_to_open(&mut self, about: AskedAbout, cx: &mut Context<Self>) {
        self.drop_lift(cx);
        self.drop_preset_question(cx);
        self.lifts_asked = self.lifts_asked.wrapping_add(1);
        let id = self.lifts_asked;
        cx.emit(WorkspaceEvent::PresetAsked {
            ticket: id,
            what: about.widenings.clone(),
        });
        let name = match &self.ai_state.presets {
            Some(state) => state.name(&about.id),
            None => about.id.word().to_owned(),
        };
        self.preset_asked = Some(PresetQuestion {
            id,
            name,
            about,
            standing: Cell::default(),
            reach: Rc::default(),
            scroll: ScrollHandle::new(),
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LIFT_PATIENCE).await;
            let _ = this.update(cx, |this, cx| {
                if this
                    .preset_asked
                    .as_ref()
                    .is_some_and(|asked| asked.id == id)
                {
                    this.drop_preset_question(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Takes the bar away without a yes. What got stricter stays.
    pub(super) fn drop_preset_question(&mut self, cx: &mut Context<Self>) {
        if let Some(asked) = self.preset_asked.take() {
            cx.emit(WorkspaceEvent::WideningDropped { ticket: asked.id });
            cx.notify();
        }
    }

    /// What the window asks before a preset opens it, if it asks. For tests.
    pub fn preset_question(&self) -> Option<&AskedAbout> {
        self.preset_asked.as_ref().map(|asked| &asked.about)
    }

    /// The questions of clients changed: what the bar has rested does not
    /// count any more.
    pub(super) fn preset_rests_anew(&mut self) {
        if let Some(asked) = &self.preset_asked {
            asked.standing.set(Standing::default());
        }
    }

    /// The user's answer. A yes counts only where the bar offers it: rested,
    /// read to its end, and no question of a client standing.
    fn answer_preset(&mut self, yes: bool, cx: &mut Context<Self>) {
        let Some(asked) = self.preset_asked.as_ref() else {
            return;
        };
        if !yes {
            self.drop_preset_question(cx);
            return;
        }
        if !self.questions.is_empty() || !asked.reach.get().end_seen {
            return;
        }
        let now = cx.background_executor().now();
        let mut standing = asked.standing.get();
        let first = standing.seen(now);
        asked.standing.set(standing);
        if first {
            self.draw_preset_when_it_counts(cx);
            return;
        }
        if !standing.takes_yes(now) {
            return;
        }
        if let Some(asked) = self.preset_asked.take() {
            cx.emit(WorkspaceEvent::PresetConfirmed {
                ticket: asked.id,
                way: AnswerWay::Click,
            });
            cx.notify();
        }
    }

    fn draw_preset_when_it_counts(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ANSWER_REST).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// The bar with every opening, if one is asked about.
    pub(super) fn preset_bar(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let asked = self.preset_asked.as_ref()?;
        let now = cx.background_executor().now();
        let free = self.questions.is_empty();
        let read = asked.reach.get().end_seen;
        if window.is_window_active() && free && read {
            let mut standing = asked.standing.get();
            let first = standing.seen(now);
            asked.standing.set(standing);
            if first {
                self.draw_preset_when_it_counts(cx);
            }
        }
        let counts = free && read && asked.standing.get().takes_yes(now);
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
        let keep = button("preset-keep", t!("preset.confirm_no").into_owned()).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window: &mut Window, cx| {
                // The keyboard stays where the user has it.
                window.prevent_default();
                this.answer_preset(false, cx)
            }),
        );
        // While a question of a client stands, or the end of the list was not
        // in view, the yes is not there at all, and the bar says why.
        let confirm = (free && read).then(|| {
            button("preset-confirm", t!("preset.confirm_yes").into_owned())
                .when(!counts, |button| button.opacity(0.5))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window: &mut Window, cx| {
                        window.prevent_default();
                        this.answer_preset(true, cx)
                    }),
                )
        });
        let how = if !free {
            t!("lift.question_first")
        } else if !read {
            t!("preset.confirm_read_all")
        } else {
            t!("lift.by_click")
        };
        let lines = preset_view::question_lines(&asked.about.widenings);
        let list = div()
            .id(("preset-question-list", asked.id))
            .debug_selector(|| "preset-question-list".into())
            .min_h_0()
            .flex_shrink(1.)
            .overflow_y_scroll()
            .track_scroll(&asked.scroll)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(t!("preset.confirm", name = asked.name.as_str()).into_owned())
                    .children(lines.into_iter().enumerate().map(|(index, line)| {
                        div()
                            .debug_selector(move || format!("preset-question-{index}"))
                            .pl(theme::m(theme::INDENT))
                            .child(line)
                    }))
                    .child(t!("preset.confirm_once").into_owned()),
            );
        // Once the list is laid out in this frame: whether its end is in view.
        let (scroll, seen) = (asked.scroll.clone(), asked.reach.clone());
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
        let answers = div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme::m(theme::PAD))
            .child(div().flex_1().min_w_0().child(how.into_owned()))
            .child(keep)
            .children(confirm);
        Some(
            div()
                .debug_selector(|| "preset-question".into())
                .flex_shrink_0()
                .max_h(window.viewport_size().height * QUESTION_SHARE - px(1.))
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
                .child(list)
                .child(answers)
                // Behind the list: it is measured when the list is.
                .child(measure),
        )
    }
}
