//! The settings page: its band with the way back, the keyboard shortcuts
//! with every key in its cap, what the page says about this installation,
//! and the notes beside the content or below it.
//!
//! Where things are comes from where the page says its rows are, never from
//! fixed pixel values. What the page paints as rectangles is read from the
//! frame.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    point, px, rgb, size, AppContext as _, Bounds, Entity, Focusable, Hsla, Modifiers, Pixels,
    ScrollDelta, ScrollEvent, TestAppContext, VisualContext, VisualTestContext,
};
use mimir_core::installed::{FileState, Installed, ManifestProblem, RunningProgram, WhereToLook};
use mimir_ui::page::{self, BAND_HEIGHT, RAIL_WIDTH, WIDE_FROM};
use mimir_ui::page_layout::CONTENT_WIDTH;
use mimir_ui::settings_page::{
    self, file_state_key, manifest_problem_key, place_key, running_key, Place, PlaceKind,
    SettingsInfo, SettingsPage, SettingsPageEvent,
};
use mimir_ui::shortcuts;
use mimir_ui::startup::{Persistence, Rendering};
use mimir_ui::theme::{GAP, INDENT, PAD, PAD_SMALL, ROW_HEIGHT, SURFACE, TEXT_LINE};

type Events = Rc<RefCell<Vec<SettingsPageEvent>>>;

/// The most the main part gets wide: its content and the edges beside it.
const MEASURE: f32 = CONTENT_WIDTH + 4. * PAD;

/// A window with nothing but the page in it. The keyboard is nowhere until
/// a test gives it to the page.
fn open(
    cx: &mut TestAppContext,
    info: SettingsInfo,
) -> (Entity<SettingsPage>, &mut VisualTestContext, Events) {
    cx.update(settings_page::init);
    let (page, cx) = cx.add_window_view(|_window, cx| SettingsPage::new(info, cx));
    let events = Events::default();
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&page, move |_, event: &SettingsPageEvent, _| {
            events.borrow_mut().push(*event)
        })
        .detach();
    });
    (page, cx, events)
}

/// An installation that differs from the default in everything.
fn other_installation() -> SettingsInfo {
    SettingsInfo {
        file: Some(PathBuf::from("/home/user/.config/mimir-rs/settings.json")),
        rendering: Rendering::Software,
        software: true,
        persistence: Persistence::None,
        places: vec![
            Place {
                kind: PlaceKind::Layout,
                path: PathBuf::from("/home/user/.local/state/mimir-rs/layout.json"),
            },
            Place {
                kind: PlaceKind::Profiles,
                path: PathBuf::from("/home/user/.local/share/mimir-rs"),
            },
            Place {
                kind: PlaceKind::TmuxSocket,
                path: PathBuf::from("/tmp/tmux-1000/mimir"),
            },
            Place {
                kind: PlaceKind::SshSockets,
                path: PathBuf::from("/run/user/1000/mimir-rs/ssh"),
            },
        ],
        instance: Some("dev".to_owned()),
        production: Some(PathBuf::from("/home/user/.local/share/mimir-rs")),
        installation: None,
        replaceable: Vec::new(),
        loose: Vec::new(),
        started_with: Default::default(),
    }
}

fn info(page: &Entity<SettingsPage>, cx: &mut VisualTestContext) -> SettingsInfo {
    page.read_with(cx, |page, _| page.info().clone())
}

fn has_keyboard(page: &Entity<SettingsPage>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| page.focus_handle(cx).is_focused(window))
}

/// Makes the window wide enough for the rail beside the main part.
fn make_wide(cx: &mut VisualTestContext) {
    cx.simulate_resize(size(px(WIDE_FROM + 300.), px(900.)));
}

/// Makes the window too narrow for the rail.
fn make_narrow(cx: &mut VisualTestContext) {
    cx.simulate_resize(size(px(WIDE_FROM - 300.), px(900.)));
}

/// Where the thing with this name was painted.
fn bounds(cx: &mut VisualTestContext, name: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(name)
        .unwrap_or_else(|| panic!("{name} was not painted"))
}

/// Where the whole page was painted.
fn room(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    bounds(cx, "settings-page")
}

/// Where the band at the top of the page was painted.
fn band(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    bounds(cx, "settings-band")
}

/// Where the part of the page that scrolls was painted: what the window
/// shows of it, not all it holds.
fn main_part(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    bounds(cx, "settings-main")
}

/// Where the rail with the notes was painted, if the page has one.
fn rail(cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    cx.debug_bounds("settings-rail")
}

/// Where the notes were painted, in the rail or under the content.
fn notes(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    bounds(cx, "settings-notes")
}

/// Where the way back was painted.
fn back_button(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    bounds(cx, "settings-back")
}

/// Where the row with the settings file was painted.
fn file_row(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    bounds(cx, "settings-file")
}

/// Where a thing with a number in its name was painted, if the page has it.
fn numbered(cx: &mut VisualTestContext, name: &str, index: usize) -> Option<Bounds<Pixels>> {
    // `debug_bounds` wants a name that lives as long as the program.
    let selector: &'static str = Box::leak(format!("{name}-{index}").into_boxed_str());
    cx.debug_bounds(selector)
}

/// Where the row of a shortcut was painted, if the page has one for this
/// place in the list.
fn shortcut_row_if_any(cx: &mut VisualTestContext, index: usize) -> Option<Bounds<Pixels>> {
    numbered(cx, "settings-shortcut", index)
}

fn shortcut_row(cx: &mut VisualTestContext, index: usize) -> Bounds<Pixels> {
    shortcut_row_if_any(cx, index)
        .unwrap_or_else(|| panic!("the page has no row for shortcut {index}"))
}

/// Where the keys of a shortcut were painted: the first cell of its row.
fn keys_cell(cx: &mut VisualTestContext, index: usize) -> Bounds<Pixels> {
    numbered(cx, "settings-keys", index)
        .unwrap_or_else(|| panic!("the page has no keys for shortcut {index}"))
}

/// Where the row of a place was painted.
fn place_row(cx: &mut VisualTestContext, index: usize) -> Bounds<Pixels> {
    numbered(cx, "settings-place", index).unwrap_or_else(|| panic!("no row for place {index}"))
}

/// A rectangle of the frame, in logical pixels.
#[derive(Debug, Clone, Copy)]
struct Painted {
    /// The part of the rectangle that shows. GPUI paints a frame side by
    /// side: the same rectangle once for each side, clipped to that side.
    bounds: Bounds<Pixels>,
    /// The rectangle before it was clipped.
    whole: Bounds<Pixels>,
    /// What it is filled with, if it is filled with one colour.
    fill: Option<Hsla>,
    /// How many square pixels it colours: all of it if it is filled, only
    /// its frame if nothing is behind the frame.
    covered: f32,
}

/// Every rectangle of the frame.
fn painted(cx: &mut VisualTestContext) -> Vec<Painted> {
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .map(|quad| {
                let whole = quad.bounds.map(|value| Pixels::from(value.0 / scale));
                let bounds = quad
                    .bounds
                    .intersect(&quad.content_mask.bounds)
                    .map(|value| Pixels::from(value.0 / scale));
                let width = f32::from(bounds.size.width);
                let height = f32::from(bounds.size.height);
                let frame = &quad.border_widths;
                let across = (frame.top.0 + frame.bottom.0) / scale * width;
                let down = (frame.left.0 + frame.right.0) / scale * height;
                let framed = (across + down).min(width * height);
                let (fill, covered) = match quad.background.as_solid() {
                    // Nothing behind the frame: the frame is all there is.
                    Some(colour) if colour.a == 0. => (None, framed),
                    fill => (fill, width * height),
                };
                Painted {
                    bounds,
                    whole,
                    fill,
                    covered,
                }
            })
            .collect()
    })
}

/// Whether two lengths are the same but for rounding to device pixels.
fn near(a: Pixels, b: Pixels) -> bool {
    (f32::from(a) - f32::from(b)).abs() < 1.
}

/// Whether the first rectangle lies in the second, but for rounding to
/// device pixels.
fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    let slack = px(0.5);
    inner.left() >= outer.left() - slack
        && inner.right() <= outer.right() + slack
        && inner.top() >= outer.top() - slack
        && inner.bottom() <= outer.bottom() + slack
}

/// Whether the first rectangle lies between the left and the right edge of
/// the second.
fn within_width(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    inner.left() >= outer.left() && inner.right() <= outer.right()
}

/// The caps of keys painted in a cell, from left to right: the rectangles
/// there that are filled with the colour of chrome.
fn caps_in(cx: &mut VisualTestContext, cell: Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
    let chrome: Hsla = rgb(SURFACE).into();
    let mut caps: Vec<Bounds<Pixels>> = painted(cx)
        .into_iter()
        .filter(|quad| quad.fill == Some(chrome) && inside(quad.whole, cell))
        .map(|quad| quad.whole)
        .collect();
    caps.sort_by(|a, b| f32::from(a.left()).total_cmp(&f32::from(b.left())));
    // A cap with its frame is painted more than once in the same place.
    caps.dedup();
    caps
}

/// How wide a shortcut is at most when every key stands in its cap, as
/// `page::keycap` and `page::keys` build them: a character of the
/// terminal's type is half an indent wide at most, a cap has its padding
/// and a frame of one pixel at either side, and the caps stand a small gap
/// apart.
fn width_in_caps(written: &str) -> f32 {
    let character = INDENT / 2.;
    let edges = 2. * (PAD_SMALL + 1. + 1.);
    let keys = page::key_pieces(written);
    let caps: f32 = keys
        .iter()
        .map(|key| key.chars().count() as f32 * character + edges)
        .sum();
    caps + PAD_SMALL * keys.len().saturating_sub(1) as f32
}

#[gpui::test]
fn the_page_has_a_row_for_every_shortcut_in_the_order_of_the_list(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open(cx, SettingsInfo::default());
    let count = shortcuts::all().len();
    assert!(count > 0);

    let rows: Vec<Bounds<Pixels>> = (0..count).map(|index| shortcut_row(cx, index)).collect();

    let room = room(cx);
    for (index, row) in rows.iter().enumerate() {
        assert!(
            row.size.height >= px(ROW_HEIGHT),
            "row {index} is a row of chrome: {row:?}"
        );
        assert!(
            row.left() >= room.left() && row.right() <= room.right(),
            "row {index} is on the page: {row:?} in {room:?}"
        );
    }
    for (index, pair) in rows.windows(2).enumerate() {
        assert!(
            pair[1].top() >= pair[0].bottom(),
            "row {} stands under row {index}: {pair:?}",
            index + 1
        );
    }
    assert_eq!(
        shortcut_row_if_any(cx, count),
        None,
        "one row each, and none beyond the list"
    );
}

#[gpui::test]
fn the_band_holds_the_way_back_and_the_main_part_starts_under_it(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open(cx, SettingsInfo::default());
    let room = room(cx);

    // The band lies across the top of the page, as high as the header of a
    // pane with a button in it.
    let band = band(cx);
    assert!(
        near(band.top(), room.top())
            && near(band.left(), room.left())
            && near(band.right(), room.right()),
        "the band is the top of the page: {band:?} in {room:?}"
    );
    assert!(near(band.size.height, px(BAND_HEIGHT)), "{band:?}");

    // The way back is found by its name, at the right end of the band, and
    // it has the height of a button.
    let back = back_button(cx);
    assert!(inside(back, band), "{back:?} in {band:?}");
    assert!(
        back.left() > band.center().x,
        "the way back is the last thing in the band: {back:?} in {band:?}"
    );
    assert!(near(back.size.height, px(ROW_HEIGHT)), "{back:?}");

    // The rest of the page is the main part.
    let main = main_part(cx);
    assert!(near(main.top(), band.bottom()), "{main:?}, {band:?}");
    assert!(near(main.bottom(), room.bottom()), "{main:?}, {room:?}");
    assert!(near(main.left(), room.left()), "{main:?}, {room:?}");
}

#[gpui::test]
fn the_main_part_starts_with_the_shortcuts_whatever_the_width(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open(cx, other_installation());

    for width in [WIDE_FROM + 300., WIDE_FROM - 300.] {
        cx.simulate_resize(size(px(width), px(900.)));
        let main = main_part(cx);
        let first = shortcut_row(cx, 0);

        // Above the first row stand the name of the section and the name of
        // its first group, and no paragraph.
        let above = first.top() - main.top();
        assert!(
            above > px(0.) && above <= px(3. * ROW_HEIGHT),
            "at {width}: the first shortcut is {above:?} under the band"
        );
        // The notes come after the content, to its right or below it.
        let notes = notes(cx);
        assert!(
            notes.left() >= main.right() - px(0.5) || notes.top() >= first.bottom(),
            "at {width}: the notes {notes:?} stand before the content {first:?}"
        );
    }
}

#[gpui::test]
fn in_a_wide_window_the_notes_stand_beside_the_content(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open(cx, other_installation());
    // High enough for all the notes: in a lower window the rail scrolls.
    cx.simulate_resize(size(px(WIDE_FROM + 300.), px(1300.)));
    let room = room(cx);
    let band = band(cx);
    let main = main_part(cx);
    let rail = rail(cx).expect("a wide window has the rail");

    // Under the band: the main part, and at its right the rail down to the
    // bottom of the page.
    assert!(near(rail.top(), band.bottom()), "{rail:?}, {band:?}");
    assert!(near(rail.bottom(), room.bottom()), "{rail:?}, {room:?}");
    // The rail ends at the right edge of the page (since 31 December 2026;
    // before, the columns followed the content at once and the rest of a
    // wide window stayed empty at their right).
    assert!(near(rail.right(), room.right()), "{rail:?}, {room:?}");
    // Before it the list of the sections, right of the content and not
    // over it; the two columns stand side by side.
    let sections = bounds(cx, "settings-sections");
    assert!(
        sections.left() >= main.right() - px(0.5),
        "{sections:?}, {main:?}"
    );
    assert!(near(rail.left(), sections.right()), "{rail:?}");
    assert!(near(rail.size.width, px(RAIL_WIDTH)), "{rail:?}");
    assert!(
        main.size.width > rail.size.width,
        "the content has the larger part: {main:?} beside {rail:?}"
    );

    // Every note is in the rail, the one about the file first.
    let notes = notes(cx);
    let file_note = bounds(cx, "settings-file-note");
    let places_note = bounds(cx, "settings-places-note");
    for note in [notes, file_note, places_note] {
        assert!(inside(note, rail), "{note:?} in {rail:?}");
    }
    assert!(places_note.top() >= file_note.bottom());

    // The content is in the main part, and the notes start beside its
    // first rows, not under its last.
    let first = shortcut_row(cx, 0);
    assert!(within_width(first, main), "{first:?} in {main:?}");
    let last = place_row(cx, 3);
    assert!(within_width(last, main), "{last:?} in {main:?}");
    assert!(
        notes.top() < first.bottom(),
        "the notes start at the top of the rail: {notes:?} beside {first:?}"
    );
}

#[gpui::test]
fn in_a_narrow_window_the_notes_follow_the_content(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open(cx, other_installation());
    make_narrow(cx);

    assert_eq!(rail(cx), None, "there is no room for the rail");
    let room = room(cx);
    let main = main_part(cx);
    assert!(
        main.size.width <= px(MEASURE) + px(0.5) && main.right() <= room.right(),
        "the main part keeps to its measure: {main:?} in {room:?}"
    );

    // Nothing is lost: both notes are the last blocks of the main part,
    // under the last row of the last table, the one about the file first.
    let last = place_row(cx, 3);
    let notes = notes(cx);
    assert!(
        notes.top() >= last.bottom(),
        "the notes follow the content: {notes:?} under {last:?}"
    );
    assert!(within_width(notes, main), "{notes:?} in {main:?}");
    let file_note = bounds(cx, "settings-file-note");
    let places_note = bounds(cx, "settings-places-note");
    assert!(inside(file_note, notes), "{file_note:?} in {notes:?}");
    assert!(inside(places_note, notes), "{places_note:?}, {notes:?}");
    assert!(places_note.top() >= file_note.bottom());
    assert!(file_note.size.height > px(0.), "{file_note:?}");
    assert!(places_note.size.height > px(0.), "{places_note:?}");
}

#[gpui::test]
fn a_click_on_the_way_back_asks_for_the_panes_once(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, SettingsInfo::default());
    let back = back_button(cx);
    assert!(back.size.width > px(0.) && back.size.height > px(0.));

    cx.simulate_click(back.center(), Modifiers::none());

    assert_eq!(*events.borrow(), [SettingsPageEvent::Closed]);
    assert!(
        !has_keyboard(&page, cx),
        "where the keyboard goes is up to the owner"
    );
}

#[gpui::test]
fn escape_in_the_page_asks_for_the_panes_once(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, SettingsInfo::default());
    cx.focus(&page);

    cx.simulate_keystrokes("escape");

    assert_eq!(*events.borrow(), [SettingsPageEvent::Closed]);
}

/// Which Mimir this is stands over the list of places, in every one. Only
/// an instance beside the user's own offers to copy the profiles, by a
/// click or by the keyboard, and only asks its owner to.
#[gpui::test]
fn the_page_says_which_instance_runs_and_only_a_named_one_offers_the_profiles(
    cx: &mut TestAppContext,
) {
    let own = SettingsInfo {
        instance: None,
        production: None,
        ..other_installation()
    };
    let (page, cx, events) = open(cx, own);
    let row = bounds(cx, "settings-instance");
    assert!(row.bottom() <= place_row(cx, 0).top());
    assert!(cx.debug_bounds("settings-copy-profiles").is_none());
    cx.focus(&page);
    cx.simulate_keystrokes("tab tab enter");
    assert!(has_keyboard(&page, cx), "two stops without the button");
    assert_eq!(*events.borrow(), []);

    page.update(cx, |page, cx| page.set_info(other_installation(), cx));
    for narrow in [true, false] {
        if narrow {
            make_narrow(cx);
        } else {
            make_wide(cx);
        }
        let button = bounds(cx, "settings-copy-profiles");
        let main = main_part(cx);
        assert!(button.left() >= main.left() && button.right() <= main.right());
        assert!(button.bottom() <= place_row(cx, 0).top());
    }
    cx.simulate_keystrokes("tab tab enter");
    assert_eq!(*events.borrow(), [SettingsPageEvent::CopyProfilesRequested]);
    cx.simulate_keystrokes("tab");
    assert!(has_keyboard(&page, cx));
}

#[gpui::test]
fn escape_does_nothing_while_the_keyboard_is_elsewhere(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, SettingsInfo::default());
    assert!(!has_keyboard(&page, cx));

    cx.simulate_keystrokes("escape");

    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn a_click_on_the_page_brings_the_keyboard_and_asks_for_nothing(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, SettingsInfo::default());
    let row = shortcut_row(cx, 0);

    cx.simulate_click(row.center(), Modifiers::none());

    assert!(has_keyboard(&page, cx));
    assert_eq!(*events.borrow(), []);

    // From here Escape leaves, as it does wherever the page has the keys.
    cx.simulate_keystrokes("escape");
    assert_eq!(*events.borrow(), [SettingsPageEvent::Closed]);
}

#[gpui::test]
fn every_key_of_a_shortcut_stands_in_its_own_cap(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open(cx, SettingsInfo::default());
    // High enough for the whole list: a cap that is out of view is not
    // painted.
    cx.simulate_resize(size(px(WIDE_FROM + 300.), px(2200.)));
    let main = main_part(cx);

    for (index, shortcut) in shortcuts::all().iter().enumerate() {
        let cell = keys_cell(cx, index);
        assert!(
            cell.bottom() <= main.bottom(),
            "row {index} is in view: {cell:?} in {main:?}"
        );
        let keys = page::key_pieces(&shortcuts::display(shortcut.keys));
        assert!(!keys.is_empty(), "{}", shortcut.keys);

        let caps = caps_in(cx, cell);

        assert_eq!(
            caps.len(),
            keys.len(),
            "{} is {keys:?}, one cap each: {caps:?}",
            shortcut.keys
        );
        for cap in &caps {
            assert!(
                cap.size.height <= px(ROW_HEIGHT) && near(cap.top(), caps[0].top()),
                "the caps of {} stand in one line: {caps:?}",
                shortcut.keys
            );
        }
        for pair in caps.windows(2) {
            assert!(
                pair[1].left() > pair[0].right(),
                "the caps of {} stand side by side, apart: {caps:?}",
                shortcut.keys
            );
        }
    }
}

#[gpui::test]
fn what_a_shortcut_does_starts_at_one_edge_in_every_row(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open(cx, SettingsInfo::default());
    let first = keys_cell(cx, 0);
    assert!(first.size.width > px(0.));

    for index in 0..shortcuts::all().len() {
        let cell = keys_cell(cx, index);
        let row = shortcut_row(cx, index);

        // The keys are the first cell of their row, as wide in every row.
        assert!(near(cell.left(), row.left()), "{cell:?} in {row:?}");
        assert!(near(cell.top(), row.top()), "{cell:?} in {row:?}");
        assert!(
            near(cell.left(), first.left()) && near(cell.right(), first.right()),
            "row {index}: {cell:?}, the first row: {first:?}"
        );
        // They stand in one line: the column is wide enough for them.
        assert!(
            near(cell.size.height, px(ROW_HEIGHT)),
            "the keys of row {index} take one line: {cell:?}"
        );
        // What the keys do has room beside them.
        assert!(row.right() > cell.right(), "{cell:?} in {row:?}");
    }
}

#[gpui::test]
fn the_column_of_the_keys_has_room_for_every_shortcut_in_both_languages(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open(cx, SettingsInfo::default());
    let column = f32::from(keys_cell(cx, 0).size.width);

    for locale in ["en", "de"] {
        for shortcut in shortcuts::all() {
            let written = shortcuts::display_in(shortcut.keys, locale);
            let needed = width_in_caps(&written);
            assert!(
                needed <= column,
                "{locale}: {written} needs {needed} pixels in caps, the column has {column}"
            );
        }
    }
}

#[gpui::test]
fn the_page_says_what_it_is_given_about_the_installation(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, SettingsInfo::default());
    assert_eq!(info(&page, cx), SettingsInfo::default());
    assert_eq!(info(&page, cx).file, None);
    // Without a file the row is there all the same, and says so.
    let row = file_row(cx);
    assert!(row.size.height >= px(ROW_HEIGHT));

    let other = other_installation();
    page.update(cx, |page, cx| page.set_info(other.clone(), cx));

    assert_eq!(info(&page, cx), other);
    assert_eq!(
        info(&page, cx).file,
        Some(PathBuf::from("/home/user/.config/mimir-rs/settings.json"))
    );
    let row = file_row(cx);
    assert!(row.size.height >= px(ROW_HEIGHT));
    let room = room(cx);
    assert!(
        row.left() >= room.left() && row.right() <= room.right(),
        "the row of the file is on the page: {row:?} in {room:?}"
    );
    // The file stands under the shortcuts.
    let last_shortcut = shortcut_row(cx, shortcuts::all().len() - 1);
    assert!(row.top() >= last_shortcut.bottom());
}

#[gpui::test]
fn a_path_too_long_for_one_line_takes_more_lines_and_is_not_cut_short(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, other_installation());
    make_narrow(cx);
    let short_file = file_row(cx);
    let short_place = place_row(cx, 0);

    let deep_file = format!("/home/user/{}settings.json", "deeper/".repeat(60));
    let deep_place = format!("/home/user/{}layout.json", "deeper/".repeat(120));
    let mut long = other_installation();
    long.file = Some(PathBuf::from(deep_file));
    long.places[0].path = PathBuf::from(deep_place);
    page.update(cx, |page, cx| page.set_info(long, cx));

    // The rows grew by the lines the paths need and stayed in the main
    // part: a path wraps, and nothing of it is left out.
    let main = main_part(cx);
    let file = file_row(cx);
    assert!(
        file.size.height >= short_file.size.height + px(2. * TEXT_LINE),
        "the path of the file takes more lines: {file:?}, before {short_file:?}"
    );
    assert!(within_width(file, main), "{file:?} in {main:?}");
    let place = place_row(cx, 0);
    assert!(
        place.size.height >= short_place.size.height + px(2. * TEXT_LINE),
        "the path of the place takes more lines: {place:?}, before {short_place:?}"
    );
    assert!(within_width(place, main), "{place:?} in {main:?}");
    // The next row starts under all of it.
    assert!(place_row(cx, 1).top() >= place.bottom());
}

/// Asserts that the page fills nothing of size: its band with the button
/// in it, and under the band hairlines and the caps of the keys.
fn assert_no_background(cx: &mut VisualTestContext) {
    let room = room(cx);
    let band = band(cx);
    let count = shortcuts::all().len();
    let cells: Vec<Bounds<Pixels>> = (0..count).map(|index| keys_cell(cx, index)).collect();
    // The keys that lead from section to section stand under their list.
    let sections = cx.debug_bounds("settings-sections-keys");
    let quads = painted(cx);
    assert!(
        !quads.is_empty(),
        "the band and the rules of the sections are rectangles"
    );
    for quad in &quads {
        let place = quad.bounds;
        assert!(
            place.size.width < room.size.width || place.size.height < room.size.height,
            "a rectangle as large as the page: {quad:?} in {room:?}"
        );
        // The band is the one filled area that crosses the page. The way
        // back in it is filled while the pointer is on it.
        if inside(place, band) {
            continue;
        }
        // Under the band a rectangle is a hairline or the cap of a key in
        // the column of the keys. A hairline colours a pixel along its
        // length, or two where it falls between device pixels.
        let longest = f32::from(place.size.width).max(f32::from(place.size.height));
        let hairline = quad.covered <= 2. * GAP * longest;
        let cap = cells
            .iter()
            .chain(&sections)
            .any(|cell| inside(place, *cell));
        assert!(
            hairline || cap,
            "under the band only hairlines and the caps of keys are painted: {quad:?}"
        );
    }
}

#[gpui::test]
fn the_page_paints_no_background(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, other_installation());

    assert_no_background(cx);

    // Nor with the keyboard in the page, nor with the pointer on the way
    // back.
    cx.focus(&page);
    assert_no_background(cx);
    let back = back_button(cx);
    cx.simulate_mouse_move(back.center(), None, Modifiers::none());
    assert_no_background(cx);

    // Nor in a window without the rail, where the notes follow the content.
    make_narrow(cx);
    assert_no_background(cx);
}

#[gpui::test]
fn a_page_longer_than_its_room_scrolls_with_the_wheel(cx: &mut TestAppContext) {
    let (_page, cx, events) = open(cx, SettingsInfo::default());
    cx.simulate_resize(size(px(700.), px(300.)));
    let room = room(cx);
    assert!(near(room.size.height, px(300.)), "the room: {room:?}");
    let main = main_part(cx);
    let last = shortcut_row(cx, shortcuts::all().len() - 1);
    assert!(
        last.top() >= main.bottom(),
        "the page is longer than its room: {last:?} in {main:?}"
    );
    // A row that is in view before and after.
    let before = shortcut_row(cx, 2);
    assert!(
        before.top() >= main.top() && before.bottom() <= main.bottom(),
        "the third row is in view: {before:?} in {main:?}"
    );
    let band_before = band(cx);
    let back_before = back_button(cx);

    cx.simulate_event(ScrollEvent {
        position: before.center(),
        delta: ScrollDelta::Lines(point(0., -3.)),
        ..Default::default()
    });

    let after = shortcut_row(cx, 2);
    let moved = before.top() - after.top();
    assert!(
        moved > px(0.),
        "the rows moved up: from {before:?} to {after:?}"
    );
    // Only the main part scrolls: the band does not go with the rows, nor
    // does the way back in it.
    assert_eq!(band(cx), band_before, "the band stays where it is");
    assert_eq!(
        back_button(cx),
        back_before,
        "the way back stays in the band, where it was before"
    );
    assert_eq!(main_part(cx), main, "the main part keeps its room");
    assert_eq!(self::room(cx), room, "the room itself stays where it is");

    // Back up, and further than there is: the page stops at its top.
    cx.simulate_event(ScrollEvent {
        position: main.center(),
        delta: ScrollDelta::Lines(point(0., 100.)),
        ..Default::default()
    });

    let again = shortcut_row(cx, 2);
    assert!(
        near(again.top(), before.top()),
        "the page is at its top again: {again:?}, at first {before:?}"
    );
    assert_eq!(*events.borrow(), [], "scrolling asks for nothing");
}

#[gpui::test]
fn the_notes_in_the_rail_stay_while_the_main_part_scrolls(cx: &mut TestAppContext) {
    let (_page, cx, events) = open(cx, other_installation());
    cx.simulate_resize(size(px(WIDE_FROM + 300.), px(300.)));
    let rail_before = rail(cx).expect("a wide window has the rail");
    let notes_before = notes(cx);
    let band_before = band(cx);
    let before = shortcut_row(cx, 2);

    cx.simulate_event(ScrollEvent {
        position: before.center(),
        delta: ScrollDelta::Lines(point(0., -3.)),
        ..Default::default()
    });

    let after = shortcut_row(cx, 2);
    assert!(
        before.top() - after.top() > px(0.),
        "the rows moved up: from {before:?} to {after:?}"
    );
    assert_eq!(notes(cx), notes_before, "the notes stay where they are");
    assert_eq!(rail(cx), Some(rail_before), "the rail stays where it is");
    assert_eq!(band(cx), band_before, "the band stays where it is");
    assert_eq!(*events.borrow(), [], "scrolling asks for nothing");
}

/// Would fail if: the rail cut off what does not fit into a low window,
/// so that the end of the notes could be read nowhere.
#[gpui::test]
fn in_a_low_window_the_notes_in_the_rail_can_be_scrolled_to_their_end(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open(cx, other_installation());
    cx.simulate_resize(size(px(WIDE_FROM + 300.), px(500.)));
    let rail_at = rail(cx).expect("a wide window has the rail");
    assert!(notes(cx).bottom() > rail_at.bottom(), "not all fits");

    cx.simulate_event(ScrollEvent {
        position: rail_at.center(),
        delta: ScrollDelta::Lines(point(0., -200.)),
        ..Default::default()
    });

    let end = notes(cx).bottom();
    assert!(
        end <= rail_at.bottom() && end > rail_at.top(),
        "the end of the notes shows: {end:?} in {rail_at:?}"
    );
}

#[gpui::test]
fn the_page_lists_every_place_where_mimir_keeps_something(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open(cx, other_installation());

    // One row per place, in the order given, below the installation.
    let file = file_row(cx);
    let mut above = file;
    for index in 0..4 {
        let row = place_row(cx, index);
        assert!(row.top() >= above.bottom() - px(0.5), "place {index}");
        assert!(row.size.height >= px(ROW_HEIGHT));
        above = row;
    }
    assert!(cx.debug_bounds("settings-place-4").is_none());
    // And the sentence that says what is in none of them.
    assert!(cx.debug_bounds("settings-places-note").is_some());

    // The list is content: it is in the main part, also where the notes
    // stand in the rail.
    make_wide(cx);
    let main = main_part(cx);
    assert!(rail(cx).is_some());
    for index in 0..4 {
        let row = place_row(cx, index);
        assert!(
            within_width(row, main),
            "place {index} is in the main part: {row:?} in {main:?}"
        );
    }
}

#[gpui::test]
fn an_installation_without_known_places_shows_no_empty_list(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open(cx, SettingsInfo::default());

    assert!(cx.debug_bounds("settings-place-0").is_none());
    assert!(cx.debug_bounds("settings-places-note").is_none());
    // The note about the settings file is there all the same.
    let notes = notes(cx);
    let file_note = bounds(cx, "settings-file-note");
    assert!(inside(file_note, notes), "{file_note:?} in {notes:?}");
}

#[test]
fn every_place_says_in_both_languages_what_is_kept_there() {
    let kinds = [
        PlaceKind::Layout,
        PlaceKind::Profiles,
        PlaceKind::TmuxSocket,
        PlaceKind::SshSockets,
        PlaceKind::ControlSocket,
        PlaceKind::HookSocket,
        PlaceKind::AskpassSocket,
        PlaceKind::AuditLog,
        PlaceKind::HostSessions,
        PlaceKind::PaneNames,
        PlaceKind::Folders,
        PlaceKind::PaneFolders,
        PlaceKind::PaneNumbers,
        PlaceKind::OldProfiles,
        PlaceKind::OldKnownHosts,
        PlaceKind::KnownHosts,
        PlaceKind::Vault,
        PlaceKind::ClaudeSettings,
        PlaceKind::Record,
        PlaceKind::OpenSessions,
        PlaceKind::Settings,
        PlaceKind::TakenOver,
        PlaceKind::Device,
        PlaceKind::VaultMarker,
        PlaceKind::VaultEnded,
        PlaceKind::SealsMade,
        PlaceKind::ApprovalRules,
        PlaceKind::DangerPatterns,
        PlaceKind::DeveloperMode,
        PlaceKind::PaneSwitches,
        PlaceKind::PaneLevels,
        PlaceKind::ApprovalSets,
        PlaceKind::OwnPresets,
        PlaceKind::ActivePreset,
        PlaceKind::OpenSwitchOwed,
        PlaceKind::PaneSets,
        PlaceKind::BarLists,
        PlaceKind::LocalHookMode,
        PlaceKind::AiClients,
        PlaceKind::AiClientKeys,
        PlaceKind::LimitsBeside,
        PlaceKind::AwaitsConfirmation,
        PlaceKind::KnownEntries,
        PlaceKind::RightsTakenOver,
        PlaceKind::RunMarks,
        PlaceKind::CrashReports,
        PlaceKind::RecordLevel,
        PlaceKind::HookLog,
        PlaceKind::LoginLog,
        PlaceKind::CoreLog,
        PlaceKind::CoreUnwritten,
        PlaceKind::HostHookSockets,
        PlaceKind::NotTakenOver,
        PlaceKind::SshKeys,
        PlaceKind::SshKeyLogins,
        PlaceKind::Installation,
        PlaceKind::RunLock,
        PlaceKind::LastWays,
        PlaceKind::IsolatedPanes,
        PlaceKind::HostHooksSeen,
        PlaceKind::RecordLimits,
    ];
    // Every kind there is: a new one has to say what is kept there too.
    assert_eq!(kinds.as_slice(), PlaceKind::ALL.as_slice());
    for locale in ["en", "de"] {
        let texts: Vec<String> = kinds
            .into_iter()
            .map(|kind| mimir_ui::text(place_key(kind), locale))
            .collect();
        for text in &texts {
            assert!(!text.starts_with("settings."), "{locale}: {text}");
            assert!(text.len() > 20, "{locale}: {text}");
        }
        let mut different = texts.clone();
        different.dedup();
        assert_eq!(different.len(), kinds.len(), "{locale}");
    }
    // Profiles never hold a password, and the page says so where they are.
    let profiles = mimir_ui::text(place_key(PlaceKind::Profiles), "en");
    assert!(profiles.contains("no password"), "{profiles}");
    // What is remembered about a session is its name, never what it showed.
    let sessions = mimir_ui::text(place_key(PlaceKind::HostSessions), "en");
    assert!(sessions.contains("Nothing a session showed"), "{sessions}");
    // Which pane ran isolated is written down, and nothing out of it
    // (`docs/SPEC.md`, "Isolation: was über ein Terminal hinaus gilt").
    let isolated = mimir_ui::text(place_key(PlaceKind::IsolatedPanes), "en");
    assert!(isolated.contains("Nothing out of the pane"), "{isolated}");
    // The pane numbers are a number of this device and nothing else.
    let numbers = mimir_ui::text(place_key(PlaceKind::PaneNumbers), "en");
    assert!(numbers.contains("never given twice"), "{numbers}");
    assert!(numbers.contains("this device"), "{numbers}");
    // The file of the old Mimir is read at the user's wish and never
    // written: the page does not list it as something Mimir keeps without
    // saying so.
    // The vault holds secrets, and the page says in what form: sealed, and
    // that the master password is not among the files.
    let vault = mimir_ui::text(place_key(PlaceKind::Vault), "en");
    assert!(
        vault.contains("sealed") && vault.contains("master password is kept nowhere"),
        "{vault}"
    );
    let old = mimir_ui::text(place_key(PlaceKind::OldProfiles), "en");
    assert!(
        old.contains("only when you ask") && old.contains("never writes"),
        "{old}"
    );
    // The same for the known hosts of the old Mimir; Mimir's own file says
    // that ssh never writes to it and how to take back what was taken.
    let old = mimir_ui::text(place_key(PlaceKind::OldKnownHosts), "en");
    assert!(
        old.contains("only when you ask") && old.contains("never writes"),
        "{old}"
    );
    let own = mimir_ui::text(place_key(PlaceKind::KnownHosts), "en");
    assert!(
        own.contains("never writes to it") && own.contains("If you delete the file"),
        "{own}"
    );
}

#[test]
fn the_names_of_the_columns_and_of_the_note_are_there_in_both_languages() {
    let keys = [
        "settings.column_setting",
        "settings.column_value",
        "settings.column_what",
        "settings.column_where",
        "settings.places_note_title",
    ];
    for locale in ["en", "de"] {
        let mut texts: Vec<String> = keys
            .into_iter()
            .map(|key| mimir_ui::text(key, locale))
            .collect();
        for text in &texts {
            assert!(!text.is_empty(), "{locale}: {texts:?}");
            assert!(!text.contains("settings."), "{locale}: {text}");
        }
        // Every name is its own.
        texts.sort();
        texts.dedup();
        assert_eq!(texts.len(), keys.len(), "{locale}: {texts:?}");
    }
}

/// An installation of one file in a directory of the test: the program,
/// with the content `abc`, and its manifest.
fn installed_in(root: &std::path::Path) -> SettingsInfo {
    use std::os::unix::fs::PermissionsExt;

    let program = root.join("mimir");
    std::fs::write(&program, "abc").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let manifest = format!(
        "{{\"version\": 1, \"commit\": \"{}\", \"installed_at\": 1766448000, \"files\": \
         [{{\"path\": \"{}\", \"mode\": \"0755\", \"sha256\": \
         \"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\"}}]}}",
        "0123456789".repeat(4),
        program.display()
    );
    std::fs::write(root.join("manifest.json"), manifest).unwrap();
    SettingsInfo {
        installation: Some(WhereToLook {
            directory: root.to_owned(),
            targets: vec![program.clone()],
            program: Some(program.clone()),
            image: program,
        }),
        ..SettingsInfo::default()
    }
}

/// What the page found of the installation, once it has looked.
fn found(page: &Entity<SettingsPage>, cx: &mut VisualTestContext) -> Option<Installed> {
    cx.run_until_parked();
    page.read_with(cx, |page, _| page.installed().cloned())
}

#[gpui::test]
fn the_page_compares_the_installed_files_each_time_it_is_opened(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().expect("a temporary directory");
    let given = installed_in(root.path());
    let (page, cx, _events) = open(cx, given.clone());

    let Some(Installed::Here(installation)) = found(&page, cx) else {
        panic!("the installation was not found");
    };
    assert_eq!(installation.running, RunningProgram::Installed);
    assert_eq!(installation.files[0].state, FileState::Fits);
    // The running program, the commit, the time, and a row for the file,
    // below the settings of this installation.
    let mut above = file_row(cx);
    for name in [
        "settings-installed",
        "settings-installed-state",
        "settings-installed-commit",
        "settings-installed-time",
        "settings-installed-file-0",
    ] {
        let row = bounds(cx, name);
        assert!(row.top() >= above.bottom() - px(0.5), "{name}: {row:?}");
        assert!(row.size.height >= px(ROW_HEIGHT), "{name}: {row:?}");
        above = row;
    }
    assert!(cx.debug_bounds("settings-installed-file-1").is_none());

    // A page that is opened after a byte changed says so.
    std::fs::write(root.path().join("mimir"), "abd").unwrap();
    let page = cx.update(|_, cx| cx.new(|cx| SettingsPage::new(given, cx)));
    let Some(Installed::Here(installation)) = found(&page, cx) else {
        panic!("the installation was not found");
    };
    assert_eq!(installation.files[0].state, FileState::Changed);
    assert_eq!(installation.running, RunningProgram::OtherContent);
}

#[gpui::test]
fn without_an_installation_the_page_says_so(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().expect("a temporary directory");
    let mut given = installed_in(root.path());
    std::fs::remove_file(root.path().join("manifest.json")).unwrap();
    let (page, cx, _events) = open(cx, given.clone());

    assert_eq!(found(&page, cx), Some(Installed::Nothing));
    assert!(cx.debug_bounds("settings-installed-state").is_some());
    assert!(cx.debug_bounds("settings-installed-commit").is_none());

    // Where nobody says where to look, there is no section.
    given.installation = None;
    page.update(cx, |page, cx| page.set_info(given, cx));
    assert_eq!(found(&page, cx), None);
    assert!(cx.debug_bounds("settings-installed").is_none());
}

#[test]
fn every_state_of_an_installation_has_its_own_words_in_both_languages() {
    for locale in ["en", "de"] {
        let mut texts: Vec<String> = FileState::ALL
            .into_iter()
            .map(file_state_key)
            .chain(RunningProgram::ALL.into_iter().map(running_key))
            .map(|key| mimir_ui::text(key, locale))
            .collect();
        let count = texts.len();
        for text in &texts {
            assert!(!text.starts_with("settings."), "{locale}: {text}");
        }
        // A sign says at a glance whether a file is as it was installed.
        for state in FileState::ALL {
            let text = mimir_ui::text(file_state_key(state), locale);
            assert_eq!(text.starts_with('✓'), state == FileState::Fits, "{text}");
        }
        texts.sort();
        texts.dedup();
        assert_eq!(texts.len(), count, "{locale}: {texts:?}");
    }
}

/// The core gives a code and the page has the sentence: a code without a
/// text in one of the languages fails here, and so does a page that shows a
/// word of the core (finding R17 of the seventh review).
#[test]
fn every_reason_against_a_manifest_has_its_own_words_in_both_languages() {
    for locale in ["en", "de"] {
        let mut texts: Vec<String> = ManifestProblem::ALL
            .iter()
            .map(|problem| mimir_ui::text(&manifest_problem_key(*problem), locale))
            .collect();
        for text in &texts {
            assert!(!text.contains("settings."), "{locale}: {text}");
        }
        texts.sort();
        texts.dedup();
        assert_eq!(texts.len(), ManifestProblem::ALL.len(), "{locale}");
    }
}

/// The name of the windows, of the desktop entry and in the installer is
/// one: otherwise the desktop shows a window without its icon.
#[test]
fn the_windows_and_the_installed_files_have_one_name() {
    let id = mimir_ui::APP_ID;
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ci");
    let read = |name: &str| std::fs::read_to_string(directory.join(name)).unwrap();
    let has_line = |text: &str, line: String| text.lines().any(|one| one.trim() == line);

    let entry = read(&format!("install/{id}.desktop"));
    assert!(has_line(&entry, format!("StartupWMClass={id}")));
    assert!(has_line(&entry, format!("Icon={id}")));
    assert!(has_line(&entry, "Terminal=false".to_owned()));
    let about = read(&format!("install/{id}.metainfo.xml"));
    assert!(has_line(&about, format!("<id>{id}</id>")));
    assert!(read(&format!("install/{id}.svg")).contains("<svg "));
    let script = read("install-local.sh");
    assert!(has_line(&script, format!("readonly APP_ID={id}")));
    // And the directory of the manifest is the one the program reads.
    let place = format!(
        "readonly INSTALL_DIR=\"$DATA_HOME/{}\"",
        mimir_core::installed::DIRECTORY
    );
    assert!(has_line(&script, place));
}

/// Finding KR-M1: who answers as the keyring is said on the settings page
/// in both languages: the path where the system tells it, else the name the
/// program gives itself as that; and one out of a pane is said to be not
/// used.
///
/// Would fail if: `owner_text` said the same of a keyring Mimir does not
/// use, or showed a name a program gives itself as if it were a path.
#[test]
fn who_answers_as_the_keyring_is_said_in_both_languages() {
    use mimir_proto::{KeyringOwner, KeyringStanding};
    use mimir_ui::keyring_words::owner_text;

    let owner = |program: &str, standing| KeyringOwner {
        process: Some(40),
        program: program.to_owned(),
        standing,
    };
    let path = "/usr/bin/gnome-keyring-daemon";
    for (locale, not_used, by_name) in [
        ("en", "does not use it", "calls itself"),
        ("de", "benutzt es", "das sich"),
    ] {
        let used = owner_text(&owner(path, KeyringStanding::Outside), locale);
        assert!(used.contains(path), "{used}");
        assert!(!used.contains(not_used), "{used}");
        let pane = owner_text(&owner(path, KeyringStanding::Pane), locale);
        assert!(pane.contains(path) && pane.contains(not_used), "{pane}");
        let named = owner_text(&owner("gnome-keyring-d", KeyringStanding::Outside), locale);
        assert!(
            named.contains("gnome-keyring-d") && named.contains(by_name),
            "{named}"
        );
        let unread = owner_text(&owner("?", KeyringStanding::Unread), locale);
        assert!(!unread.contains('?') && !unread.contains("%{"), "{unread}");
        assert!(!unread.contains("settings."), "{unread}");
    }
}

/// The row of the keyring shows who answers above what Mimir holds there.
#[gpui::test]
fn the_row_of_the_keyring_is_there_once_the_owner_said_what_is_held(cx: &mut TestAppContext) {
    let (page, cx, _) = open(cx, other_installation());
    make_wide(cx);
    assert!(cx.debug_bounds("settings-keyring-held").is_none());
    let one = settings_page::KeyringHeld::Entries {
        by: None,
        entries: vec!["Build box".to_owned()],
    };
    page.update(cx, |page, cx| page.set_keyring_held(one, cx));
    cx.run_until_parked();
    let without = bounds(cx, "settings-keyring-held");
    let two = settings_page::KeyringHeld::Entries {
        by: Some("What answers: /usr/bin/gnome-keyring-daemon".to_owned()),
        entries: (0..20)
            .map(|number| format!("Build box {number}"))
            .collect(),
    };
    page.update(cx, |page, cx| page.set_keyring_held(two, cx));
    cx.run_until_parked();
    let with = bounds(cx, "settings-keyring-held");
    assert!(with.size.height > without.size.height);
}

// What Mimir is built from (docs/SPEC.md, "Bestandteile und Lizenzen").

/// The page shows a summary, and the whole list only when it is opened:
/// then in the place of the content, and Escape closes the list before it
/// leaves the page. Fails if `render` builds the list while it is closed
/// (the row of the first block would be painted), and if `close` leaves the
/// page while the list is open (revert the first lines of
/// `SettingsPage::close`).
#[gpui::test]
fn the_whole_list_of_parts_opens_in_the_place_of_the_content_and_escape_closes_it_first(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx, other_installation());
    cx.focus(&page);

    // Closed: no list. (The summary is the last section and may lie below
    // what the window shows; `built_from::tests` holds what is in it.)
    assert_eq!(cx.debug_bounds("settings-built-from-whole"), None);
    assert!(!page.read_with(cx, |page, _| page.built_from_shown()));

    page.update(cx, |page, cx| page.show_built_from(true, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-built-from-whole").is_some());
    // The content is not built beside it.
    assert_eq!(cx.debug_bounds("settings-built-from-licence-0"), None);
    assert_eq!(shortcut_row_if_any(cx, 0), None);
    // The band with the way back stays.
    assert!(back_button(cx).size.width > px(0.));

    cx.simulate_keystrokes("escape");
    assert!(!page.read_with(cx, |page, _| page.built_from_shown()));
    assert_eq!(*events.borrow(), [], "the first Escape closes the list");
    assert!(shortcut_row_if_any(cx, 0).is_some());

    cx.simulate_keystrokes("escape");
    assert_eq!(*events.borrow(), [SettingsPageEvent::Closed]);
}

// The states of the page (docs/UI-SEITEN.md, "Die Teile einer Seite").

/// A section of which the page holds the fact says how it stands, and the
/// list of the sections explains the marks it shows. Fails if the installed
/// program gets no mark once it was compared, or if the list shows marks
/// without saying what they mean.
#[gpui::test]
fn the_list_of_the_sections_shows_how_the_installed_program_stands(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().expect("a temporary directory");
    let (page, cx, _events) = open(cx, installed_in(root.path()));
    make_wide(cx);
    let Some(Installed::Here(_)) = found(&page, cx) else {
        panic!("the installation was not found");
    };
    // Shortcuts, this installation, the installed program.
    let list = bounds(cx, "settings-sections");
    let name = bounds(cx, "settings-sections-2");
    let mark = bounds(cx, "settings-sections-2-mark");
    assert!(inside(mark, name), "{mark:?} in {name:?}");
    assert!(mark.size.width > px(0.), "{mark:?}");
    let legend = bounds(cx, "settings-sections-legend");
    assert!(inside(legend, list), "{legend:?} in {list:?}");
    assert!(legend.top() >= name.bottom(), "{legend:?} under {name:?}");
    // The head of the section is still one row, with its mark in it.
    let head = bounds(cx, "settings-installed");
    assert!(near(head.size.height, px(ROW_HEIGHT)), "{head:?}");
}
