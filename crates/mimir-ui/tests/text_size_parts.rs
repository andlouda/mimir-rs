//! The text size (docs/SPEC.md, "Schriftgröße") in the parts that paint
//! text themselves or lay out a table: the text field, the view of an
//! answer and the table of the vault. At a larger step they grow in the
//! ratio of the size, the pointer finds what is painted under it, and the
//! rows and columns of a table keep their order without overlapping.
//!
//! Where things are comes from where the window says they are, never from
//! fixed pixel values; each part is measured at the default size first and
//! then at the larger step in the same window.

use std::path::PathBuf;

use gpui::{
    point, px, rgb, size, Bounds, Entity, Hsla, Modifiers, MouseButton, Pixels, Point,
    TestAppContext, VisualContext, VisualTestContext,
};
use mimir_proto::{SecretSlot, VaultMemory, VaultStatus};
use mimir_ui::markdown::{self, DocPoint, MarkdownView};
use mimir_ui::text_field::{self, TextField};
use mimir_ui::theme::{self, TextSize, PROSE_LINE, ROW_HEIGHT, TEXT, TEXT_LINE};
use mimir_ui::vault_page::{self, KeptRow, VaultPage, VaultView};

/// The larger step the tests use.
const LARGER: u32 = 18;

fn larger() -> TextSize {
    TextSize::from_pixels(LARGER).expect("a step")
}

/// Draws the window at this text size, as the workspace does when the user
/// chooses one.
fn set_text_size(cx: &mut VisualTestContext, text_size: TextSize) {
    cx.update(|window, _| theme::apply_text_size(text_size, window));
    cx.run_until_parked();
}

/// Whether two lengths are the same but for rounding to whole pixels.
fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1.
}

/// Whether the first rectangle ends before the second begins, left to
/// right, but for rounding to device pixels.
fn before(first: Bounds<Pixels>, second: Bounds<Pixels>) -> bool {
    first.right() <= second.left() + px(0.5)
}

/// Whether the first rectangle ends above the second, but for rounding.
fn above(first: Bounds<Pixels>, second: Bounds<Pixels>) -> bool {
    first.bottom() <= second.top() + px(0.5)
}

/// Whether the first rectangle lies in the second, but for rounding.
fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    let slack = px(0.5);
    inner.left() >= outer.left() - slack
        && inner.right() <= outer.right() + slack
        && inner.top() >= outer.top() - slack
        && inner.bottom() <= outer.bottom() + slack
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    // `debug_bounds` wants a name that lives as long as the program.
    let name: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(name)
        .unwrap_or_else(|| panic!("{selector} was not painted"))
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

// The text field.

/// Where the character at a byte offset was painted: its left edge, half
/// way up the line.
fn field_at(field: &Entity<TextField>, cx: &mut VisualTestContext, offset: usize) -> Point<Pixels> {
    field
        .read_with(cx, |field, _| field.position_of(offset))
        .expect("the field was painted")
}

/// The cursor bars in the window: thin quads in the colour of text. The
/// border of a field with the keyboard has that colour too, but its quads
/// are as wide as the field.
fn cursor_bars(cx: &mut VisualTestContext) -> Vec<Bounds<Pixels>> {
    let colour: Hsla = rgb(TEXT).into();
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .filter(|quad| quad.background.as_solid() == Some(colour))
            .map(|quad| quad.bounds.map(|value| Pixels::from(value.0 / scale)))
            .filter(|quad| quad.size.width < px(2.))
            .collect()
    })
}

/// How far the field advances over six characters, and how high the field
/// and its cursor are.
fn field_measures(field: &Entity<TextField>, cx: &mut VisualTestContext) -> (f32, f32, f32) {
    let advance = f32::from(field_at(field, cx, 6).x - field_at(field, cx, 0).x);
    let height = f32::from(bounds(cx, "text-field").size.height);
    let bars = cursor_bars(cx);
    assert_eq!(bars.len(), 1, "one cursor: {bars:?}");
    (advance, height, f32::from(bars[0].size.height))
}

#[gpui::test]
fn a_text_field_grows_with_the_text_size_and_a_click_finds_the_character(cx: &mut TestAppContext) {
    cx.update(text_field::init);
    let (field, cx) = cx.add_window_view(|_window, cx| TextField::new(cx));
    cx.focus(&field);
    field.update(cx, |field, cx| field.set_text("hello world", cx));
    cx.run_until_parked();
    let (advance, height, line) = field_measures(&field, cx);

    set_text_size(cx, larger());
    let scale = larger().scale();
    let (larger_advance, larger_height, larger_line) = field_measures(&field, cx);

    // The characters, the line and the row of the field grow in the ratio
    // of the size.
    assert!(
        near(larger_advance, advance * scale),
        "{advance} → {larger_advance}"
    );
    assert!(larger_advance > advance);
    assert!(near(height, ROW_HEIGHT), "{height}");
    assert!(near(larger_height, ROW_HEIGHT * scale), "{larger_height}");
    assert!(near(line, TEXT_LINE), "{line}");
    assert!(near(larger_line, TEXT_LINE * scale), "{larger_line}");
    // The line of text stays inside the row of the field.
    let cursor = cursor_bars(cx)[0];
    assert!(inside(cursor, bounds(cx, "text-field")), "{cursor:?}");

    // A click just right of where a character begins puts the cursor in
    // front of that character, and the cursor is painted there.
    for offset in [3, 6, 10] {
        let place = field_at(&field, cx, offset);
        cx.simulate_click(point(place.x + px(1.), place.y), Modifiers::none());
        let selection = field.read_with(cx, |field, _| field.selection());
        assert_eq!(selection, offset..offset);
        let bar = cursor_bars(cx)[0];
        assert!(
            (f32::from(bar.left()) - f32::from(place.x)).abs() < 1.,
            "offset {offset}: the cursor {bar:?} at {place:?}"
        );
    }
}

// The view of an answer.

const SENTENCE: &str = "The quick brown fox jumps over the lazy dog.";

fn answer_at(
    view: &Entity<MarkdownView>,
    cx: &mut VisualTestContext,
    index: usize,
) -> Point<Pixels> {
    view.read_with(cx, |view, _| view.position_of(DocPoint::new(0, index)))
        .expect("the block was laid out")
}

fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
}

/// How far the answer advances over four characters, and how high its one
/// line is.
fn answer_measures(view: &Entity<MarkdownView>, cx: &mut VisualTestContext) -> (f32, f32) {
    let advance = f32::from(answer_at(view, cx, 4).x - answer_at(view, cx, 0).x);
    let block = view
        .read_with(cx, |view, _| view.block_bounds(0))
        .expect("the block was laid out");
    (advance, f32::from(block.size.height))
}

#[gpui::test]
fn dragging_over_an_answer_at_a_larger_size_selects_the_words_under_the_pointer(
    cx: &mut TestAppContext,
) {
    cx.update(markdown::init);
    let (view, cx) = cx.add_window_view(|_window, cx| MarkdownView::new(SENTENCE, cx));
    cx.run_until_parked();
    let (advance, line) = answer_measures(&view, cx);

    set_text_size(cx, larger());
    let scale = larger().scale();
    let (larger_advance, larger_line) = answer_measures(&view, cx);
    assert!(
        near(larger_advance, advance * scale),
        "{advance} → {larger_advance}"
    );
    assert!(near(line, PROSE_LINE), "{line}");
    assert!(near(larger_line, PROSE_LINE * scale), "{larger_line}");

    // From the "q" of "quick" to the space behind "fox".
    let from = SENTENCE.find("quick").unwrap();
    let to = SENTENCE.find(" jumps").unwrap();
    let start = answer_at(&view, cx, from);
    let end = answer_at(&view, cx, to);
    drag(cx, start, end);
    assert_eq!(clipboard(cx).as_deref(), Some("quick brown fox"));
    let selection = view.read_with(cx, |view, _| view.selection());
    assert_eq!(
        selection,
        Some((DocPoint::new(0, from), DocPoint::new(0, to)))
    );
}

// The table of the vault.

fn kept_row(profile: &str, name: Option<&str>, slot: SecretSlot) -> KeptRow {
    KeptRow {
        profile: profile.to_owned(),
        name: name.map(str::to_owned),
        slot,
        hop: None,
    }
}

/// An open vault with four kept secrets, one of a profile that is gone.
fn unlocked() -> VaultView {
    VaultView {
        status: Some(VaultStatus::Unlocked),
        kept: vec![
            kept_row("p-build", Some("Build server"), SecretSlot::Login),
            kept_row("p-lab", Some("Lab"), SecretSlot::Login),
            kept_row("p-lab", Some("Lab"), SecretSlot::Jump),
            kept_row("p-old", None, SecretSlot::Login),
        ],
        directory: Some(PathBuf::from("/home/someone/.local/share/mimir-rs/vault")),
        ..VaultView::default()
    }
}

/// The table as painted: the names of the columns, and for each row the
/// row, its profile, its secret and its action.
struct Table {
    heads: [Bounds<Pixels>; 2],
    rows: Vec<[Bounds<Pixels>; 4]>,
}

fn table(cx: &mut VisualTestContext) -> Table {
    let heads = [
        bounds(cx, "vault-head-profile"),
        bounds(cx, "vault-head-secret"),
    ];
    let rows = (0..4)
        .map(|index| {
            [
                bounds(cx, &format!("vault-row-{index}")),
                bounds(cx, &format!("vault-profile-{index}")),
                bounds(cx, &format!("vault-secret-{index}")),
                bounds(cx, &format!("vault-delete-{index}")),
            ]
        })
        .collect();
    Table { heads, rows }
}

/// What holds at every size: each cell in its row under its column, the
/// columns in their order and apart, the rows one under the other.
fn assert_table_laid_out(table: &Table) {
    let [profiles, secrets] = table.heads;
    assert!(before(profiles, secrets), "{profiles:?}, {secrets:?}");
    for (index, [row, profile, secret, delete]) in table.rows.iter().copied().enumerate() {
        for cell in [profile, secret, delete] {
            assert!(inside(cell, row), "row {index}: {cell:?} in {row:?}");
        }
        assert!(above(secrets, row), "row {index}");
        assert!(near(f32::from(profile.left()), f32::from(profiles.left())));
        assert!(near(f32::from(secret.left()), f32::from(secrets.left())));
        assert!(
            before(profile, secret),
            "row {index}: {profile:?}, {secret:?}"
        );
        // The action stands behind the secret, or on a line of its own.
        assert!(
            before(secret, delete) || above(secret, delete),
            "row {index}: {secret:?}, {delete:?}"
        );
    }
    for pair in table.rows.windows(2) {
        assert!(
            above(pair[0][0], pair[1][0]),
            "{:?}, {:?}",
            pair[0][0],
            pair[1][0]
        );
    }
}

#[gpui::test]
fn the_table_of_the_vault_keeps_its_columns_and_rows_apart_at_a_larger_size(
    cx: &mut TestAppContext,
) {
    cx.update(vault_page::init);
    let (_page, cx) = cx.add_window_view(|_window, cx| {
        VaultPage::new(unlocked(), Some(VaultMemory::PROTECTED), cx)
    });
    cx.simulate_resize(size(px(2400.), px(2400.)));
    cx.run_until_parked();
    let at_default = table(cx);
    assert_table_laid_out(&at_default);

    set_text_size(cx, larger());
    let scale = larger().scale();
    let at_larger = table(cx);
    assert_table_laid_out(&at_larger);

    // The columns are wider, and the rows higher, in the ratio of the size.
    let column = |table: &Table| f32::from(table.heads[1].left() - table.heads[0].left());
    assert!(
        near(column(&at_larger), column(&at_default) * scale),
        "{} → {}",
        column(&at_default),
        column(&at_larger)
    );
    for (index, (small, large)) in at_default.rows.iter().zip(&at_larger.rows).enumerate() {
        let (small, large) = (
            f32::from(small[0].size.height),
            f32::from(large[0].size.height),
        );
        assert!(large > small, "row {index}: {small} → {large}");
        assert!(
            large >= small * scale - 2.,
            "row {index}: {small} → {large}"
        );
    }
}
