//! The parts every page is built from below its band
//! (`mimir_ui::page_parts`): the head of a section with its bright rule,
//! the name of a group, a row of a ledger, and the marks of a state.
//!
//! Where things are comes from where the parts say they are, never from
//! fixed pixel values. What the parts paint as rectangles is read from the
//! frame.

use gpui::{
    div, prelude::*, px, rgb, size, Bounds, Context, Hsla, Pixels, ScrollHandle, TestAppContext,
    VisualTestContext, Window,
};
use mimir_ui::page_layout::{PageLayout, SECTION_GAP};
use mimir_ui::page_parts::{self, Status, HEAD_RULE_ABOVE};
use mimir_ui::theme::{
    self, m, AgentState, FAILED, HEAD_RULE, LINE, MONO_FONT, ROW_HEIGHT, TEXT_LINE, TEXT_SIZE,
};

/// How high the block above the head is.
const ABOVE: f32 = 40.;

/// A sheet as a page builds it: something above, then the head of a
/// section, the name of a group, and a row.
struct Sheet {
    stands: Option<(Status, String)>,
}

impl Render for Sheet {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let head = page_parts::section_head("Installed program".to_owned(), self.stands.clone())
            .debug_selector(|| "head".into());
        let group = page_parts::group("In the window".to_owned()).debug_selector(|| "group".into());
        let value = div().debug_selector(|| "value".into()).child("in software");
        let row = page_parts::row("Window is drawn", value).debug_selector(|| "row".into());
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family(MONO_FONT)
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .child(
                div()
                    .debug_selector(|| "above".into())
                    .h(m(ABOVE))
                    .flex_none(),
            )
            .child(head)
            .child(group)
            .child(row)
    }
}

fn open(
    cx: &mut TestAppContext,
    stands: Option<(Status, String)>,
    width: f32,
) -> &mut VisualTestContext {
    let (_sheet, cx) = cx.add_window_view(|_window, _cx| Sheet { stands });
    cx.simulate_resize(size(px(width), px(600.)));
    cx.run_until_parked();
    cx
}

fn bounds(cx: &mut VisualTestContext, name: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(name)
        .unwrap_or_else(|| panic!("{name} is not painted"))
}

/// Whether two lengths are the same but for rounding to device pixels.
fn near(a: Pixels, b: Pixels) -> bool {
    (f32::from(a) - f32::from(b)).abs() < 1.
}

/// Every rectangle of the frame in logical pixels: what shows of it, and
/// what it is filled with if that is one colour.
fn painted(cx: &mut VisualTestContext) -> Vec<(Bounds<Pixels>, Option<Hsla>)> {
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .map(|quad| {
                let shown = quad
                    .bounds
                    .intersect(&quad.content_mask.bounds)
                    .map(|value| Pixels::from(value.0 / scale));
                (shown, quad.background.as_solid())
            })
            .collect()
    })
}

/// The rectangles of the frame that are filled with this colour.
fn filled_with(cx: &mut VisualTestContext, colour: u32) -> Vec<Bounds<Pixels>> {
    let colour: Hsla = rgb(colour).into();
    painted(cx)
        .into_iter()
        .filter(|(_, fill)| *fill == Some(colour))
        .map(|(shown, _)| shown)
        .collect()
}

/// Fails if the marks of two states are one glyph, if a state borrows a
/// disc of the agents, or if anything but a failure lights a lamp.
#[test]
fn every_status_has_a_mark_of_its_own_and_only_a_failure_has_a_lamp() {
    let marks: Vec<&str> = Status::ALL.into_iter().map(Status::mark).collect();
    let mut different = marks.clone();
    different.sort_unstable();
    different.dedup();
    assert_eq!(different.len(), Status::ALL.len(), "{marks:?}");
    // The ring, the disc and the tick are the agents'.
    for agent in [AgentState::Working, AgentState::Waiting, AgentState::Done] {
        assert!(!marks.contains(&agent.mark()), "{}", agent.mark());
    }
    // What failed has the cross and the lamp of everything that failed.
    assert_eq!(Status::Failed.mark(), AgentState::Failed.mark());
    for status in Status::ALL {
        assert_eq!(
            status.colour() == FAILED,
            status == Status::Failed,
            "{status:?}"
        );
        assert_ne!(status.colour(), theme::WAITING, "{status:?}: amber waits");
    }
    assert_eq!(Status::of(true), Status::On);
    assert_eq!(Status::of(false), Status::Off);
}

#[test]
fn the_legend_has_words_for_every_mark_in_both_languages() {
    let keys = [
        "page.status_on",
        "page.status_off",
        "page.status_missing",
        "page.status_risky",
        "page.status_failed",
    ];
    assert_eq!(keys.len(), Status::ALL.len());
    for locale in ["en", "de"] {
        let mut texts: Vec<String> = keys
            .into_iter()
            .map(|key| mimir_ui::text(key, locale))
            .collect();
        for text in &texts {
            assert!(
                !text.is_empty() && !text.starts_with("page."),
                "{locale}: {text}"
            );
        }
        texts.sort();
        texts.dedup();
        assert_eq!(texts.len(), keys.len(), "{locale}: {texts:?}");
    }
}

/// The head of a section is one row high and stands a section's room under
/// what is above it, as before it had a rule of its own colour: the rule is
/// painted in that room and takes none. Fails if the rule is given a place
/// in the layout (every row under every head would move), if it has the
/// colour of the hairlines (three rectangles would have it then), or if it
/// does not run across the head.
#[gpui::test]
fn the_rule_of_a_section_is_bright_and_takes_no_room(cx: &mut TestAppContext) {
    let cx = open(cx, None, 700.);
    let above = bounds(cx, "above");
    let head = bounds(cx, "head");
    assert!(near(head.size.height, px(ROW_HEIGHT)), "{head:?}");
    assert!(
        near(head.top() - above.bottom(), px(SECTION_GAP)),
        "{head:?} under {above:?}"
    );

    let rules = filled_with(cx, HEAD_RULE);
    assert_eq!(rules.len(), 1, "one bright rule: {rules:?}");
    let rule = rules[0];
    assert!(rule.size.height <= px(1.5), "{rule:?}");
    assert!(
        near(rule.left(), head.left()) && near(rule.right(), head.right()),
        "{rule:?} across {head:?}"
    );
    // In the room above the head, and nearer to the head than to what is
    // above: the rule belongs to the name under it.
    assert!(
        near(head.top() - rule.bottom(), px(HEAD_RULE_ABOVE - 1.)),
        "{rule:?} above {head:?}"
    );
    assert!(rule.top() - above.bottom() > head.top() - rule.bottom());
}

/// Fails if a part fills an area: under the band a page paints lines and
/// nothing else, because every painted area costs time at each key press.
#[gpui::test]
fn the_parts_paint_lines_and_fill_nothing(cx: &mut TestAppContext) {
    let stands = Some((Status::Risky, "started elsewhere".to_owned()));
    let cx = open(cx, stands, 700.);
    let quads = painted(cx);
    assert!(quads.len() >= 3, "the rule and two hairlines: {quads:?}");
    for (shown, _) in quads {
        let least = f32::from(shown.size.width).min(f32::from(shown.size.height));
        assert!(least <= 1.5, "more than a line: {shown:?}");
    }
    // The name of a group and a row of a ledger stand on hairlines.
    let lines = filled_with(cx, LINE);
    for name in ["group", "row"] {
        let part = bounds(cx, name);
        assert!(
            lines
                .iter()
                .any(|line| near(line.bottom(), part.bottom()) && line.size.width > px(100.)),
            "{name} {part:?} has no hairline under it: {lines:?}"
        );
    }
    assert!(near(bounds(cx, "group").size.height, px(ROW_HEIGHT)));
    assert!(bounds(cx, "row").size.height >= px(ROW_HEIGHT));
}

/// Fails if the standing of a section is cut or runs past the edge where
/// the head is too narrow for the name and the standing: it goes under the
/// name, and the head gets higher.
#[gpui::test]
fn the_standing_of_a_section_goes_under_its_name_in_a_narrow_head(cx: &mut TestAppContext) {
    let words = "is not the installed one: it was started from another place";
    for (width, one_line) in [(1400., true), (220., false)] {
        let cx = open(cx, Some((Status::Risky, words.to_owned())), width);
        let head = bounds(cx, "head");
        assert!(head.right() <= px(width) + px(0.5), "{width}: {head:?}");
        assert_eq!(
            near(head.size.height, px(ROW_HEIGHT)),
            one_line,
            "{width}: {head:?}"
        );
        // What follows the head starts under all of it.
        assert!(bounds(cx, "group").top() >= head.bottom() - px(0.5));
    }
}

/// Fails if a value is squeezed beside its label in a narrow row: it goes
/// under the label, and the hairline keeps the two one row.
#[gpui::test]
fn a_row_puts_its_value_under_its_label_where_it_is_narrow(cx: &mut TestAppContext) {
    for (width, beside) in [(900., true), (240., false)] {
        let cx = open(cx, None, width);
        let (row, value) = (bounds(cx, "row"), bounds(cx, "value"));
        assert!(value.right() <= px(width) + px(0.5), "{width}: {value:?}");
        assert!(
            value.top() >= row.top() && value.bottom() <= row.bottom(),
            "{width}: {value:?} in {row:?}"
        );
        let first_line = value.top() - row.top() < px(ROW_HEIGHT);
        assert_eq!(first_line, beside, "{width}: {value:?} in {row:?}");
    }
}

/// The list of the sections explains the marks it shows and no others.
/// Fails if a section without a known state is given one, or if the marks
/// of the frame before stay.
#[test]
fn the_list_of_the_sections_knows_which_marks_it_shows() {
    let mut layout = PageLayout::new(&ScrollHandle::new());
    layout.section("Shortcuts".to_owned(), 0);
    assert!(layout.marks_used().is_empty());
    layout.section_marked("Started with".to_owned(), 1, Some(Status::Risky));
    layout.section_marked("Installed".to_owned(), 2, Some(Status::On));
    layout.section_marked("Runtime".to_owned(), 3, Some(Status::Risky));
    layout.section_marked("Places".to_owned(), 4, None);
    assert_eq!(layout.marks_used(), [Status::On, Status::Risky]);
    layout.begin();
    assert!(layout.marks_used().is_empty());
}
