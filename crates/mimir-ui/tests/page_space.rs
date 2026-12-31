//! The room around controls (`docs/SPEC.md`, "Seiten statt Dialoge";
//! `docs/UI-SEITEN.md`, "Maße"): one scale with named steps, and what every
//! control gets from the parts the pages share.
//!
//! What the owner said (31 December 2026): the buttons should have some
//! room in every direction, it all looks packed together. So a button has
//! room between its frame and its words, two controls stand apart, a row of
//! controls stands clear of the text above and below it, and nothing that
//! is clicked is lower than a row.
//!
//! Where things are comes from where the parts say they are, never from
//! fixed pixel values.

use gpui::{
    div, prelude::*, px, size, Bounds, Context, Pixels, TestAppContext, VisualTestContext, Window,
};
use mimir_ui::page::{self, Tone};
use mimir_ui::page_layout::{ENTRY_GAP, LINE_GAP, PARAGRAPH_GAP, SECTION_GAP};
use mimir_ui::page_parts;
use mimir_ui::settings_page::{self, SettingsInfo, SettingsPage};
use mimir_ui::theme::{
    m, BUTTON_PAD, CONTROL_CLEAR, CONTROL_GAP, HIT_MIN, INDENT, MONO_FONT, PAD, PAD_SMALL,
    ROW_HEIGHT, SPACE_APART, SPACE_NEAR, SPACE_ROOMY, SPACE_TIGHT, SPACE_WIDE, TEXT_LINE,
    TEXT_SIZE,
};

/// Half a pixel for rounding.
const SLACK: f32 = 0.5;

/// The steps of the scale stand in one order, and what the pages called
/// their gaps before the scale had names are steps of it: there is one
/// scale and not two.
#[test]
fn there_is_one_scale_of_room_and_its_steps_have_names() {
    let steps = [
        SPACE_TIGHT,
        SPACE_NEAR,
        SPACE_ROOMY,
        SPACE_APART,
        SPACE_WIDE,
    ];
    for pair in steps.windows(2) {
        assert!(pair[0] < pair[1], "{steps:?}");
    }
    assert_eq!((PAD_SMALL, PAD), (SPACE_TIGHT, SPACE_NEAR));
    assert_eq!((LINE_GAP, PARAGRAPH_GAP), (SPACE_TIGHT, SPACE_NEAR));
    assert_eq!((ENTRY_GAP, SECTION_GAP), (SPACE_APART, SPACE_WIDE));
}

/// What a control gets at least. Fails when one of them is set below what
/// the owner asked for, or below a row of the terminal.
#[test]
fn the_least_room_of_a_control_is_on_the_scale() {
    assert!(HIT_MIN >= ROW_HEIGHT, "{HIT_MIN}");
    assert!(BUTTON_PAD >= SPACE_ROOMY, "{BUTTON_PAD}");
    assert!(CONTROL_GAP >= SPACE_NEAR, "{CONTROL_GAP}");
    assert!(CONTROL_CLEAR >= SPACE_NEAR, "{CONTROL_CLEAR}");
    // The frame of a button, as the pages count it for a column of actions.
    assert_eq!(page::BUTTON_FRAME, 2. * (BUTTON_PAD + 1.));
}

/// A sentence, a row of three buttons, a sentence, and a field with its
/// button, built from the parts the pages share.
struct Sheet;

impl Render for Sheet {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let button = |name: &'static str, words: &'static str| {
            page::button_look(div(), Tone::Plain, false)
                .debug_selector(move || name.into())
                .child(
                    div()
                        .debug_selector(move || format!("{name}-words"))
                        .child(words),
                )
        };
        let field = div()
            .w(m(INDENT * 10.))
            .h(m(TEXT_LINE))
            .debug_selector(|| "field".into());
        div()
            .size_full()
            .font_family(MONO_FONT)
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .flex()
            .flex_col()
            .child(page::note("What is chosen here.".to_owned()).debug_selector(|| "above".into()))
            .child(
                page_parts::controls()
                    .debug_selector(|| "controls".into())
                    .child(button("first", "Observe"))
                    .child(button("second", "Production: everything asks"))
                    .child(button("third", "Open development")),
            )
            .child(page::note("What it changes.".to_owned()).debug_selector(|| "below".into()))
            .child(page::beside().child(field).child(button("fourth", "Save")))
    }
}

fn bounds(cx: &mut VisualTestContext, name: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(name)
        .unwrap_or_else(|| panic!("{name} is not painted"))
}

fn open_sheet(cx: &mut TestAppContext, width: f32) -> &mut VisualTestContext {
    let (_sheet, cx) = cx.add_window_view(|_window, _cx| Sheet);
    cx.simulate_resize(size(px(width), px(600.)));
    cx.run_until_parked();
    cx
}

/// Fails when the words of a button stand right at its frame, or when a
/// button is lower than a row.
#[gpui::test]
fn a_button_has_room_inside_and_is_a_row_high(cx: &mut TestAppContext) {
    let cx = open_sheet(cx, 1000.);
    for name in ["first", "second", "third", "fourth"] {
        let button = bounds(cx, name);
        let words = bounds(cx, Box::leak(format!("{name}-words").into_boxed_str()));
        let before = f32::from(words.left() - button.left());
        let behind = f32::from(button.right() - words.right());
        assert!(
            before >= BUTTON_PAD - SLACK,
            "{name}: {before} before its words"
        );
        assert!(
            behind >= BUTTON_PAD - SLACK,
            "{name}: {behind} behind its words"
        );
        assert!(
            f32::from(button.size.height) >= HIT_MIN - SLACK,
            "{name}: {button:?}"
        );
        assert!(
            words.top() >= button.top() && words.bottom() <= button.bottom(),
            "{name}: {words:?} in {button:?}"
        );
    }
}

/// What the owner saw on the settings page: the buttons of a choice stood
/// four pixels apart and four pixels under their sentence. Fails without
/// the least gap between two controls, side by side and one above the
/// other, and without the clear room above and below their row.
#[gpui::test]
fn controls_stand_apart_and_clear_of_the_text_around_them(cx: &mut TestAppContext) {
    // Wide: one row. Narrow: the buttons wrap, each to a line of its own.
    for width in [1000., 300.] {
        let cx = open_sheet(cx, width);
        let at = format!("in {width}");
        let row = [
            bounds(cx, "first"),
            bounds(cx, "second"),
            bounds(cx, "third"),
        ];
        for pair in row.windows(2) {
            let beside = f32::from(pair[1].left() - pair[0].right());
            let under = f32::from(pair[1].top() - pair[0].bottom());
            assert!(
                beside >= CONTROL_GAP - SLACK || under >= CONTROL_GAP - SLACK,
                "{at}: {pair:?} stand {beside} and {under} apart"
            );
        }
        if width > 900. {
            assert_eq!(row[0].top(), row[2].top(), "{at}: one row: {row:?}");
        } else {
            assert!(row[2].top() > row[0].bottom(), "{at}: wrapped: {row:?}");
        }
        // No button runs past the edge.
        for button in row {
            assert!(button.right() <= px(width) + px(SLACK), "{at}: {button:?}");
        }
        let (above, below) = (bounds(cx, "above"), bounds(cx, "below"));
        let clear_above = f32::from(row[0].top() - above.bottom());
        let clear_below = f32::from(below.top() - row[2].bottom());
        assert!(clear_above >= CONTROL_CLEAR - SLACK, "{at}: {clear_above}");
        assert!(clear_below >= CONTROL_CLEAR - SLACK, "{at}: {clear_below}");
        // A field and the button beside it.
        let (field, save) = (bounds(cx, "field"), bounds(cx, "fourth"));
        let gap = f32::from(save.left() - field.right());
        assert!(gap >= CONTROL_GAP - SLACK, "{at}: {gap} beside the field");
    }
}

/// On the settings page itself: the sizes of the text in the band are
/// neighbours like any others. Fails when the page sets a gap of its own
/// below the least one.
#[gpui::test]
fn on_the_settings_page_neighbouring_buttons_stand_apart(cx: &mut TestAppContext) {
    cx.update(settings_page::init);
    let (_page, cx) =
        cx.add_window_view(|_window, cx| SettingsPage::new(SettingsInfo::default(), cx));
    cx.simulate_resize(size(px(1400.), px(900.)));
    cx.run_until_parked();
    let sizes = [
        bounds(cx, "settings-text-size-12"),
        bounds(cx, "settings-text-size-14"),
        bounds(cx, "settings-text-size-16"),
        bounds(cx, "settings-text-size-18"),
        bounds(cx, "settings-text-size-20"),
    ];
    for pair in sizes.windows(2) {
        let gap = f32::from(pair[1].left() - pair[0].right());
        assert!(gap >= CONTROL_GAP - SLACK, "{pair:?}: {gap} apart");
    }
    for button in sizes {
        assert!(
            f32::from(button.size.height) >= HIT_MIN - SLACK,
            "{button:?}"
        );
    }
}
