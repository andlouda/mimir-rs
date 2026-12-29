//! How a full page is laid out: how wide its text gets, what stands beside
//! what, how far things are apart, and the list of its sections. Every page
//! in the place of the panes takes its layout from here and measures
//! nothing of its own (docs/UI-SEITEN.md; docs/SPEC.md, "Seiten statt
//! Dialoge"). What the parts look like is in [`crate::page`].
//!
//! # Four steps of width
//!
//! ```text
//! narrow        one column, a value under its name, a bar with the section
//! medium        names beside their values, the same bar
//! wide          the content, and the list of the sections at its right
//! very wide     the content, the list, and the notes in the rail
//! ```
//!
//! The step comes from the width of the page itself ([`PageLayout::step`]),
//! so it is right beside an open sidebar and an open agent panel as well.
//! The content starts at the left edge at every step: nothing jumps when
//! the width changes, and the list of the sections does not stand right
//! beside the sidebar, where two lists would read as one.
//!
//! # A page declares its sections
//!
//! While it builds its blocks, a page says where a section starts:
//! [`PageLayout::begin`], then [`PageLayout::section`] with the name and
//! the number of the block. The blocks have to be the only children of the
//! part that scrolls ([`main_part`]), because the scroll handle counts them.
//! The list, the bar and the keys follow from that.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use gpui::{
    actions, canvas, div, point, prelude::*, px, rgb, AnyElement, Canvas, Context, Div, Focusable,
    KeyBinding, MouseButton, MouseDownEvent, Pixels, ScrollHandle, SharedString, Size, Stateful,
    Window,
};
use rust_i18n::t;

use crate::page::{self, Tone, RAIL_WIDTH, WIDE_FROM};
use crate::shortcuts;
use crate::theme::{
    self, m, GAP, INDENT, LINE, PAD, PAD_SMALL, ROW_HEIGHT, SURFACE_RAISED, TEXT, TEXT_FAINT,
    TEXT_MUTED, TEXT_SMALL,
};

actions!(
    page_layout,
    [
        /// Scrolls the page to its next section.
        NextSection,
        /// Scrolls the page to the section before.
        PreviousSection,
        /// Shows every explanation of the page whole, or its first sentence.
        ToggleExplanations,
    ]
);

/// The keys of the sections and of the explanations, as GPUI writes them.
const NEXT_KEYS: &str = "ctrl-pagedown";
const PREVIOUS_KEYS: &str = "ctrl-pageup";
const EXPLAIN_KEYS: &str = "f1";

// The one scale of room on a page. Each step is at least half as much again
// as the one before, so that what belongs together is seen and not read.

/// Between the lines of one entry: its name, its level, what it does.
pub const LINE_GAP: f32 = PAD_SMALL;
/// Between two paragraphs about the same thing.
pub const PARAGRAPH_GAP: f32 = PAD;
/// Between two entries of a list.
pub const ENTRY_GAP: f32 = 2. * PAD;
/// Above the name of a section.
pub const SECTION_GAP: f32 = 4. * PAD;

/// The most a line of prose gets wide: about 75 characters.
pub const READING_WIDTH: f32 = INDENT * 32.;
/// The most the content of a page of text and switches gets wide: 80 cells.
/// A page that is a table keeps to [`page::MAIN_MAX_WIDTH`] instead.
pub const CONTENT_WIDTH: f32 = INDENT * 40.;
/// How wide the list of the sections is: 26 cells. A longer name takes
/// another line.
pub const SECTIONS_WIDTH: f32 = INDENT * 13.;

/// From this width of the page on a name has its value beside it.
pub const MEDIUM_FROM: f32 = 560.;
/// From this width on the list of the sections stands beside the content,
/// which still has its full measure.
pub const SECTIONS_FROM: f32 = 940.;

// Each step has the room for what it puts side by side.
const _: () = assert!(SECTIONS_FROM >= CONTENT_WIDTH + 4. * PAD + SECTIONS_WIDTH);
const _: () = assert!(WIDE_FROM >= CONTENT_WIDTH + 4. * PAD + SECTIONS_WIDTH + RAIL_WIDTH);

/// How far under the top of the main part a section may start and still be
/// the one that is read.
const READ_LINE: f32 = 3. * ROW_HEIGHT;
/// How wide the mark of the current section is, as in the sidebar.
const MARK: f32 = 2.;

/// How much room a page has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum WidthStep {
    Narrow,
    Medium,
    Wide,
    VeryWide,
}

impl WidthStep {
    /// The step of a page of this width in pixels, at this scale of the
    /// text: larger text needs more room for the same.
    pub fn of(width: f32, scale: f32) -> Self {
        // By multiplying, as every measure of the page is scaled.
        if width >= WIDE_FROM * scale {
            WidthStep::VeryWide
        } else if width >= SECTIONS_FROM * scale {
            WidthStep::Wide
        } else if width >= MEDIUM_FROM * scale {
            WidthStep::Medium
        } else {
            WidthStep::Narrow
        }
    }

    /// Whether the two cells of an entry stand side by side.
    pub fn cells_beside(self) -> bool {
        self >= WidthStep::Medium
    }

    /// Whether the list of the sections stands beside the content; else the
    /// bar above the content says which section it is.
    pub fn sections_beside(self) -> bool {
        self >= WidthStep::Wide
    }

    /// Whether the notes stand in the rail; else they follow the content.
    pub fn notes_beside(self) -> bool {
        self >= WidthStep::VeryWide
    }
}

/// Which section is read: the last one that starts at or above the line
/// `line` below the top of what is shown. `starts` are the places of the
/// sections from the top of the content, `scrolled` is how far it is
/// scrolled down.
pub fn section_at(starts: &[f32], scrolled: f32, line: f32) -> usize {
    starts
        .iter()
        .rposition(|start| *start <= scrolled + line)
        .unwrap_or(0)
}

/// How far down the content is scrolled for something that starts at
/// `start`, where `most` is all there is to scroll.
pub fn scrolled_to(start: f32, most: f32) -> f32 {
    start.min(most).max(0.)
}

/// What stands between the parts of an explanation in the locales: every
/// second part is one that can be put away. Which part that is, whoever
/// writes the text decides and no rule about sentences: a part that says what
/// a choice does not give, what stays readable or what a program could change
/// is never one of them.
const FOLD: char = '‖';

/// An explanation as it is written, without the marks in it.
pub fn whole(text: &str) -> String {
    text.replace(FOLD, "")
}

/// The same without the parts that can be put away; `None` where there are
/// none.
pub fn in_short(text: &str) -> Option<String> {
    text.contains(FOLD).then(|| {
        let shown: String = text.split(FOLD).step_by(2).collect();
        shown.trim_end().to_owned()
    })
}

/// A section of the page as the frame that is shown has it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Section {
    title: String,
    /// Which block of the main part it starts with.
    block: usize,
}

/// What a page keeps about its layout.
pub struct PageLayout {
    /// The part of the page that scrolls.
    scroll: ScrollHandle,
    /// How much of the window's width is not the page's: the sidebar and
    /// the panel. They keep their width when the window changes its own, so
    /// this and the window give the width of the page before it is laid
    /// out. Nothing until the page was laid out once.
    beside: Rc<Cell<Option<f32>>>,
    /// How large the page was, and for which step it was built, when it was
    /// last laid out.
    laid_out: Rc<Cell<Option<(Size<Pixels>, WidthStep)>>>,
    sections: Vec<Section>,
    /// The section the user went to last, and where the content was
    /// scrolled then. At the end of a page several short sections are in
    /// view: until the user scrolls, the one they chose is the one read.
    jumped: Option<(usize, Pixels)>,
    /// The first block of that section, for the next step of Tab.
    landing: Option<usize>,
    /// Whether the explanations are shown whole, and which are the other
    /// way round.
    all_open: bool,
    other_way: HashSet<&'static str>,
}

/// A page that is laid out here.
pub trait LaidOut: Focusable + Sized + 'static {
    fn page_layout(&mut self) -> &mut PageLayout;
}

impl PageLayout {
    /// The layout of a page whose main part has this scroll handle.
    pub fn new(scroll: &ScrollHandle) -> Self {
        Self {
            scroll: scroll.clone(),
            beside: Rc::default(),
            laid_out: Rc::default(),
            sections: Vec::new(),
            jumped: None,
            landing: None,
            all_open: false,
            other_way: HashSet::new(),
        }
    }

    /// How much room the page has in this frame.
    pub fn step(&self, window: &Window) -> WidthStep {
        let window_width = f32::from(window.viewport_size().width);
        let width = window_width - self.beside.get().unwrap_or(0.);
        WidthStep::of(width, theme::scale(window))
    }

    /// Lies over the whole page and paints nothing: it measures the page.
    /// Where the frame was built for another step than the page has room
    /// for (the first one beside a sidebar, or when the sidebar opens), the
    /// page is drawn once more. So it is where the frame names another
    /// section than the one that is read now that the text is laid out
    /// ([`PageLayout::settle`]).
    pub fn measure<P: LaidOut>(&self, drawn: WidthStep, cx: &Context<P>) -> Canvas<()> {
        let beside = self.beside.clone();
        let laid_out = self.laid_out.clone();
        let sections = self.has_sections();
        let named = self.current();
        let chosen = self.chosen();
        let page = cx.entity().downgrade();
        canvas(
            move |bounds, window, cx| {
                let now = Some((bounds.size, drawn));
                let another = laid_out.replace(now) != now;
                if sections {
                    let page = page.clone();
                    // Not now: this frame is being laid out.
                    window.defer(cx, move |_, cx| {
                        let _ = page.update(cx, |page, cx| {
                            let chosen = chosen.filter(|_| another);
                            if page.page_layout().settle(chosen, named) {
                                cx.notify();
                            }
                        });
                    });
                }
                let width = f32::from(bounds.size.width);
                let taken = f32::from(window.viewport_size().width) - width;
                if beside.get() == Some(taken) {
                    return;
                }
                beside.set(Some(taken));
                if WidthStep::of(width, theme::scale(window)) != drawn {
                    // Not now: this frame is being laid out.
                    window.defer(cx, move |_, cx| {
                        let _ = page.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// A new frame is built: its sections are said anew.
    pub fn begin(&mut self) {
        self.sections.clear();
    }

    /// The next section starts with this block of the main part.
    pub fn section(&mut self, title: String, block: usize) {
        self.sections.push(Section { title, block });
    }

    /// Where a block starts, from the top of the content, as last laid out.
    fn start_of(&self, block: usize) -> Option<f32> {
        let top = self.scroll.bounds().top();
        let block = self.scroll.bounds_for_item(block)?;
        Some(f32::from(block.top() - top))
    }

    /// The section the user went to, as long as they did not scroll since.
    fn chosen(&self) -> Option<usize> {
        let (section, there) = self.jumped?;
        let stayed = f32::from(self.scroll.offset().y - there).abs() < 1.;
        (stayed && section < self.sections.len()).then_some(section)
    }

    /// After a frame was laid out: whether it has to be drawn once more. In a
    /// page of another size the text breaks elsewhere and the sections start
    /// elsewhere: the one the user went to (`chosen`) is brought back to where
    /// they put it. And the frame named the section that was read (`named`)
    /// by the places of the frame before.
    fn settle(&mut self, chosen: Option<usize>, named: usize) -> bool {
        if let Some(section) = chosen {
            let (landing, before) = (self.landing, self.jumped);
            self.jump_to(section);
            self.landing = landing;
            if self.jumped != before {
                return true;
            }
        }
        self.current() != named
    }

    /// The section that is read.
    pub fn current(&self) -> usize {
        let offset = self.scroll.offset().y;
        if let Some(section) = self.chosen() {
            return section;
        }
        let starts: Vec<f32> = self
            .sections
            .iter()
            .map_while(|section| self.start_of(section.block))
            .collect();
        section_at(&starts, -f32::from(offset), READ_LINE)
    }

    /// Scrolls to a section of the shown frame.
    pub fn jump_to(&mut self, section: usize) {
        let Some(block) = self.sections.get(section).map(|section| section.block) else {
            return;
        };
        let start = if section == 0 {
            // With the first section the page is at its very top.
            0.
        } else {
            match self.start_of(block) {
                Some(start) => start,
                None => return,
            }
        };
        let most = f32::from(self.scroll.max_offset().y);
        let to = px(-scrolled_to(start, most));
        self.scroll.set_offset(point(self.scroll.offset().x, to));
        self.jumped = Some((section, to));
        self.landing = Some(block);
    }

    /// To the next section or the one before; nothing beyond the ends.
    pub fn step_section(&mut self, forward: bool) {
        let current = self.current();
        if forward {
            self.jump_to(current + 1);
        } else {
            self.jump_to(current.saturating_sub(1));
        }
    }

    /// The first block of the section the user went to since this was last
    /// asked: Tab goes on from there and not from where it was.
    pub fn take_landing(&mut self) -> Option<usize> {
        self.landing.take()
    }

    /// Whether the user went to a section and has not pressed Tab since: the
    /// keyboard stays on the page as a whole then.
    pub fn has_landing(&self) -> bool {
        self.landing.is_some()
    }

    /// Whether there is more than one section to go to.
    pub fn has_sections(&self) -> bool {
        self.sections.len() > 1
    }

    /// Whether the explanation with this name is shown whole.
    pub fn is_open(&self, name: &str) -> bool {
        self.all_open != self.other_way.contains(name)
    }

    fn toggle(&mut self, name: &'static str) {
        if !self.other_way.remove(name) {
            self.other_way.insert(name);
        }
    }

    fn toggle_all(&mut self) {
        self.all_open = !self.all_open;
        self.other_way.clear();
    }
}

/// Goes to a section of a page as the user asked. The keyboard goes with it,
/// to the page as a whole: Enter does not press what the keyboard was on
/// before, which may be out of sight now, and Tab leads to the first control
/// of the section ([`PageLayout::take_landing`]).
fn go<P: LaidOut>(
    page: &mut P,
    to: impl FnOnce(&mut PageLayout),
    window: &mut Window,
    cx: &mut Context<P>,
) {
    to(page.page_layout());
    if page.page_layout().landing.is_some() {
        page.focus_handle(cx).focus(window, cx);
    }
    cx.notify();
}

/// Where Tab leads after a jump to the section that starts with `block`: to
/// the first stop in it, or back to the last one before it. `place` is the
/// block a stop stands in, and `None` for one of the band.
pub fn landing_stop<S: Copy>(
    order: &[S],
    place: impl Fn(&S) -> Option<usize>,
    block: usize,
    forward: bool,
) -> Option<S> {
    let after = |stop: &S| place(stop).is_some_and(|at| at >= block);
    let first = order.iter().position(after);
    if forward {
        return first.map(|first| order[first]);
    }
    let before = first.unwrap_or(order.len()).checked_sub(1)?;
    Some(order[before])
}

/// The key bindings of a page with sections, for its own key context.
pub fn keys(context: &'static str) -> [KeyBinding; 3] {
    [
        KeyBinding::new(NEXT_KEYS, NextSection, Some(context)),
        KeyBinding::new(PREVIOUS_KEYS, PreviousSection, Some(context)),
        KeyBinding::new(EXPLAIN_KEYS, ToggleExplanations, Some(context)),
    ]
}

/// Has the root of a page answer the keys of [`keys`].
pub fn with_keys<P: LaidOut, E: InteractiveElement>(root: E, cx: &mut Context<P>) -> E {
    root.on_action(cx.listener(|page: &mut P, _: &NextSection, window, cx| {
        go(page, |layout| layout.step_section(true), window, cx);
    }))
    .on_action(
        cx.listener(|page: &mut P, _: &PreviousSection, window, cx| {
            go(page, |layout| layout.step_section(false), window, cx);
        }),
    )
    .on_action(cx.listener(|page: &mut P, _: &ToggleExplanations, _, cx| {
        page.page_layout().toggle_all();
        cx.notify();
    }))
}

/// The part of a page that scrolls, as wide as the room there is and no
/// wider than its measure. Its blocks are its only children. It sets no
/// background: a cleared window is black already.
pub fn main_part(name: &'static str, scroll: &ScrollHandle, measure: f32) -> Stateful<Div> {
    div()
        .id(name)
        .debug_selector(move || name.into())
        .flex_1()
        .min_w_0()
        .h_full()
        .max_w(m(measure))
        .flex()
        .flex_col()
        .overflow_y_scroll()
        .track_scroll(scroll)
}

/// What stands under the band: the main part, and at its right, one after
/// the other, what the step of the page puts beside it.
pub fn body(main: Stateful<Div>, beside: impl IntoIterator<Item = AnyElement>) -> Div {
    div().flex_1().min_h_0().flex().child(main).children(beside)
}

/// A block of a page of text and switches: as wide as its measure, never
/// squeezed when the content is taller than the window.
pub fn block() -> Div {
    div().flex_none().w_full().max_w(m(CONTENT_WIDTH))
}

/// A list whose entries stand clearly apart.
pub fn entries() -> Div {
    div().flex().flex_col().gap(m(ENTRY_GAP))
}

/// One entry: what it is called, and beside it, or under it in a narrow
/// row, what it is.
pub fn entry(name: Div, words: Div) -> Div {
    page::form_row(name, words).gap_y(m(LINE_GAP))
}

/// The list of the sections beside the content. The one that is read has a
/// bar at its left edge and is brighter, like the open page in the sidebar.
pub fn section_list<P: LaidOut>(
    name: &'static str,
    layout: &PageLayout,
    cx: &mut Context<P>,
) -> Stateful<Div> {
    let current = layout.current();
    let mut list = div()
        .id(name)
        .debug_selector(move || name.into())
        .w(m(SECTIONS_WIDTH))
        .flex_none()
        .h_full()
        .px(m(PAD))
        .py(m(2. * PAD))
        .flex()
        .flex_col()
        .overflow_y_scroll();
    for (index, section) in layout.sections.iter().enumerate() {
        let here = index == current;
        let mark = div()
            .absolute()
            .left_0()
            .top(m(PAD_SMALL))
            .bottom(m(PAD_SMALL))
            .w(m(MARK))
            .bg(rgb(TEXT));
        list = list.child(
            div()
                .id((name, index))
                .debug_selector(move || format!("{name}-{index}"))
                .relative()
                .flex_none()
                .min_h(m(ROW_HEIGHT))
                .py(m(PAD_SMALL))
                .pl(m(PAD))
                .cursor_pointer()
                .text_color(rgb(if here { TEXT } else { TEXT_MUTED }))
                .hover(|style| style.text_color(rgb(TEXT)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |page: &mut P, _: &MouseDownEvent, window, cx| {
                        // Else the click itself gives the keyboard away after.
                        window.prevent_default();
                        go(page, |layout| layout.jump_to(index), window, cx);
                    }),
                )
                .child(section.title.clone())
                .when(here, |row| row.child(mark)),
        );
    }
    let hint = |keys: &str, words: String| {
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(m(LINE_GAP))
            .child(page::keys(&shortcuts::display(keys)))
            .child(words)
    };
    list.child(
        div()
            .debug_selector(move || format!("{name}-keys"))
            .flex_none()
            .mt(m(ENTRY_GAP))
            .pl(m(PAD))
            .flex()
            .flex_col()
            .gap(m(PARAGRAPH_GAP))
            .text_size(m(TEXT_SMALL))
            .text_color(rgb(TEXT_FAINT))
            .child(hint(NEXT_KEYS, t!("page.next_section").into_owned()))
            .child(hint(
                PREVIOUS_KEYS,
                t!("page.previous_section").into_owned(),
            ))
            .child(hint(EXPLAIN_KEYS, t!("page.all_explanations").into_owned())),
    )
}

/// The bar under the band where the list has no room: which section is
/// read, which of how many it is, and the way to its neighbours.
pub fn section_bar<P: LaidOut>(
    name: &'static str,
    layout: &PageLayout,
    cx: &mut Context<P>,
) -> Div {
    let current = layout.current();
    let count = layout.sections.len();
    let title = layout
        .sections
        .get(current)
        .map(|section| section.title.clone())
        .unwrap_or_default();
    let way = |forward: bool, part: &'static str, words: String| {
        let selector = SharedString::from(format!("{name}-{part}"));
        let found = selector.clone();
        let button = div()
            .id(selector)
            .debug_selector(move || found.to_string())
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |page: &mut P, _: &MouseDownEvent, window, cx| {
                    // Else the click itself gives the keyboard away after.
                    window.prevent_default();
                    go(page, |layout| layout.step_section(forward), window, cx);
                }),
            )
            .child(words);
        page::button_look(button, Tone::Plain, false)
    };
    let previous = way(false, "previous", t!("page.previous").into_owned());
    let next = way(true, "next", t!("page.next").into_owned());
    let place = t!("page.section_of", at = current + 1, count = count).into_owned();
    div()
        .debug_selector(move || name.into())
        .relative()
        .flex_none()
        .w_full()
        .px(m(PAD))
        .py(m(PAD_SMALL))
        .flex()
        .items_center()
        .gap(m(PAD))
        .child(
            div()
                .debug_selector(move || format!("{name}-names-{current}"))
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(rgb(TEXT))
                .child(title),
        )
        .child(
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_size(m(TEXT_SMALL))
                .text_color(rgb(TEXT_FAINT))
                .child(place),
        )
        .child(previous)
        .child(next)
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(GAP))
                .bg(rgb(LINE)),
        )
}

/// An explanation: what always stands there, and the rest behind a button
/// ([`in_short`]). What the text says is never lost, only put away.
pub fn explained<P: LaidOut>(
    name: &'static str,
    text: &str,
    layout: &PageLayout,
    cx: &mut Context<P>,
) -> Div {
    let words = |text: String| page::note(text).max_w(m(READING_WIDTH));
    let Some(short) = in_short(text) else {
        return div().flex_none().child(words(text.to_owned()));
    };
    let open = layout.is_open(name);
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(m(LINE_GAP))
        .child(words(if open { whole(text) } else { short }))
        .child(div().flex().child(more_button(name, open, cx)))
}

/// The button that shows or puts away the rest of an explanation, or of
/// all the explanations of a list.
pub fn more_button<P: LaidOut>(
    name: &'static str,
    open: bool,
    cx: &mut Context<P>,
) -> Stateful<Div> {
    let label = if open {
        t!("page.less").into_owned()
    } else {
        t!("page.more").into_owned()
    };
    let button = div()
        .id(name)
        .debug_selector(move || name.into())
        .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |page: &mut P, _: &MouseDownEvent, _, cx| {
                page.page_layout().toggle(name);
                cx.notify();
            }),
        )
        .child(label);
    page::button_look(button, Tone::Plain, false)
}

/// What is on and what is off, the first line of a section with switches.
/// A side with nothing in it says so.
pub fn standing(on: &[String], off: &[String]) -> String {
    let list = |names: &[String]| {
        if names.is_empty() {
            t!("page.nothing").into_owned()
        } else {
            names.join(", ")
        }
    };
    t!("page.standing", on = list(on), off = list(off)).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Fails when a threshold is compared the wrong way round or the scale
    // of the text is left out.
    #[test]
    fn the_step_follows_the_width_and_the_size_of_the_text() {
        for scale in [1., 20. / 14.] {
            for (from, below, at) in [
                (MEDIUM_FROM, WidthStep::Narrow, WidthStep::Medium),
                (SECTIONS_FROM, WidthStep::Medium, WidthStep::Wide),
                (WIDE_FROM, WidthStep::Wide, WidthStep::VeryWide),
            ] {
                assert_eq!(WidthStep::of(from * scale - 1., scale), below);
                assert_eq!(WidthStep::of(from * scale, scale), at);
            }
        }
        assert_eq!(WidthStep::of(0., 1.), WidthStep::Narrow);
    }

    #[test]
    fn a_wider_step_puts_more_side_by_side_and_never_less() {
        let steps = [
            WidthStep::Narrow,
            WidthStep::Medium,
            WidthStep::Wide,
            WidthStep::VeryWide,
        ];
        let beside = steps.map(|step| {
            [
                step.cells_beside(),
                step.sections_beside(),
                step.notes_beside(),
            ]
            .into_iter()
            .filter(|beside| *beside)
            .count()
        });
        assert_eq!(beside, [0, 1, 2, 3]);
    }

    #[test]
    fn the_scale_of_room_grows_by_half_at_least() {
        let scale = [LINE_GAP, PARAGRAPH_GAP, ENTRY_GAP, SECTION_GAP];
        for pair in scale.windows(2) {
            assert!(pair[1] >= 1.5 * pair[0], "{pair:?}");
        }
    }

    #[test]
    fn the_section_that_is_read_is_the_last_one_that_started() {
        let starts = [0., 400., 900.];
        assert_eq!(section_at(&starts, 0., 50.), 0);
        assert_eq!(section_at(&starts, 349., 50.), 0);
        assert_eq!(section_at(&starts, 350., 50.), 1);
        assert_eq!(section_at(&starts, 5000., 50.), 2);
        assert_eq!(section_at(&[], 10., 50.), 0);
    }

    #[test]
    fn a_jump_never_scrolls_past_the_end() {
        assert_eq!(scrolled_to(300., 1000.), 300.);
        assert_eq!(scrolled_to(1300., 1000.), 1000.);
        assert_eq!(scrolled_to(300., 0.), 0.);
    }

    #[test]
    fn an_explanation_puts_away_only_what_its_text_marks() {
        let text = "What it is. ‖How it is made. ‖What it never gives.";
        assert_eq!(in_short(text).unwrap(), "What it is. What it never gives.");
        assert_eq!(
            whole(text),
            "What it is. How it is made. What it never gives."
        );
        assert_eq!(in_short("One. ‖Two."), Some("One.".to_owned()));
        assert_eq!(in_short("One. Two."), None);
    }

    // Fails when a name opens another explanation than its own, or the key
    // for all of them leaves some the other way round.
    #[test]
    fn one_explanation_opens_alone_and_the_key_opens_all() {
        let mut layout = PageLayout::new(&ScrollHandle::new());
        assert!(!layout.is_open("a"));
        layout.toggle("a");
        assert!(layout.is_open("a") && !layout.is_open("b"));
        layout.toggle_all();
        assert!(layout.is_open("a") && layout.is_open("b"));
        layout.toggle("a");
        assert!(!layout.is_open("a") && layout.is_open("b"));
        layout.toggle_all();
        assert!(!layout.is_open("a") && !layout.is_open("b"));
    }

    #[test]
    fn tab_after_a_jump_leads_into_the_section_and_back_out_of_it() {
        // The band, then blocks 1, 4 and 6.
        let order = [(0, None), (1, Some(1)), (2, Some(4)), (3, Some(6))];
        let to =
            |block, forward| landing_stop(&order, |stop| stop.1, block, forward).map(|stop| stop.0);
        assert_eq!((to(4, true), to(4, false)), (Some(2), Some(1)));
        assert_eq!((to(5, true), to(5, false)), (Some(3), Some(2)));
        // Nothing to press in the last section.
        assert_eq!((to(7, true), to(7, false)), (None, Some(3)));
    }

    #[test]
    fn a_jump_before_the_first_frame_goes_nowhere() {
        let mut layout = PageLayout::new(&ScrollHandle::new());
        layout.jump_to(3);
        layout.section("One".to_owned(), 0);
        layout.section("Two".to_owned(), 4);
        layout.jump_to(1);
        assert_eq!(layout.take_landing(), None);
        assert_eq!(layout.current(), 0);
    }
}
