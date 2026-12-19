//! The settings page: the list of keyboard shortcuts, what the page says
//! about this installation, and the two ways back to the panes.
//!
//! Where things are comes from where the page says its rows are, never from
//! fixed pixel values. What the page paints as rectangles is read from the
//! frame.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    point, px, size, Bounds, Entity, Focusable, Modifiers, Pixels, ScrollDelta, ScrollEvent,
    TestAppContext, VisualContext, VisualTestContext,
};
use mimir_ui::settings_page::{
    self, place_key, Place, PlaceKind, SettingsInfo, SettingsPage, SettingsPageEvent,
};
use mimir_ui::shortcuts;
use mimir_ui::startup::{Persistence, Rendering};
use mimir_ui::theme::ROW_HEIGHT;

type Events = Rc<RefCell<Vec<SettingsPageEvent>>>;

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
    }
}

fn info(page: &Entity<SettingsPage>, cx: &mut VisualTestContext) -> SettingsInfo {
    page.read_with(cx, |page, _| page.info().clone())
}

fn has_keyboard(page: &Entity<SettingsPage>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| page.focus_handle(cx).is_focused(window))
}

/// Where the whole page was painted.
fn room(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    cx.debug_bounds("settings-page")
        .expect("the page was painted")
}

/// Where the way back was painted.
fn back_button(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    cx.debug_bounds("settings-back")
        .expect("the way back was painted")
}

/// Where the row with the settings file was painted.
fn file_row(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    cx.debug_bounds("settings-file")
        .expect("the row of the settings file was painted")
}

/// Where the row of a shortcut was painted, if the page has one for this
/// place in the list.
fn shortcut_row_if_any(cx: &mut VisualTestContext, index: usize) -> Option<Bounds<Pixels>> {
    // `debug_bounds` wants a name that lives as long as the program.
    let selector: &'static str = Box::leak(format!("settings-shortcut-{index}").into_boxed_str());
    cx.debug_bounds(selector)
}

fn shortcut_row(cx: &mut VisualTestContext, index: usize) -> Bounds<Pixels> {
    shortcut_row_if_any(cx, index)
        .unwrap_or_else(|| panic!("the page has no row for shortcut {index}"))
}

/// Every rectangle of the frame, in logical pixels.
fn painted(cx: &mut VisualTestContext) -> Vec<Bounds<Pixels>> {
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .map(|quad| quad.bounds.map(|value| Pixels::from(value.0 / scale)))
            .collect()
    })
}

fn area(bounds: Bounds<Pixels>) -> f32 {
    f32::from(bounds.size.width) * f32::from(bounds.size.height)
}

/// Whether two lengths are the same but for rounding to device pixels.
fn near(a: Pixels, b: Pixels) -> bool {
    (f32::from(a) - f32::from(b)).abs() < 1.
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

/// Asserts that the frame fills no rectangle as large as the page, and
/// next to nothing altogether.
fn assert_no_background(cx: &mut VisualTestContext) {
    let room = room(cx);
    let quads = painted(cx);
    assert!(
        !quads.is_empty(),
        "the hairlines between the groups are rectangles"
    );
    for quad in &quads {
        assert!(
            quad.size.width < room.size.width || quad.size.height < room.size.height,
            "a rectangle as large as the page: {quad:?} in {room:?}"
        );
    }
    // Everything the page fills, taken together, is less than one row
    // across the page: hairlines and nothing of size.
    let filled: f32 = quads.iter().copied().map(area).sum();
    let one_row = f32::from(room.size.width) * ROW_HEIGHT;
    assert!(
        filled < one_row,
        "the page fills {filled} square pixels: {quads:?}"
    );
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
}

#[gpui::test]
fn a_page_longer_than_its_room_scrolls_with_the_wheel(cx: &mut TestAppContext) {
    let (_page, cx, events) = open(cx, SettingsInfo::default());
    cx.simulate_resize(size(px(700.), px(300.)));
    let room = room(cx);
    assert!(near(room.size.height, px(300.)), "the room: {room:?}");
    let last = shortcut_row(cx, shortcuts::all().len() - 1);
    assert!(
        last.top() >= room.bottom(),
        "the page is longer than its room: {last:?} in {room:?}"
    );
    // A row that is in view before and after.
    let before = shortcut_row(cx, 2);
    assert!(
        before.top() >= room.top() && before.bottom() <= room.bottom(),
        "the third row is in view: {before:?} in {room:?}"
    );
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
    // The page scrolls as one: its head goes with the rows.
    let back_after = back_button(cx);
    assert!(
        near(back_before.top() - back_after.top(), moved),
        "the head moved as far as the rows: from {back_before:?} to {back_after:?}"
    );
    assert_eq!(self::room(cx), room, "the room itself stays where it is");

    // Back up, and further than there is: the page stops at its top.
    cx.simulate_event(ScrollEvent {
        position: room.center(),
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
fn the_page_lists_every_place_where_mimir_keeps_something(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open(cx, other_installation());

    // One row per place, in the order given, below the installation.
    let file = file_row(cx);
    let mut above = file;
    for index in 0..4 {
        let name: &'static str = Box::leak(format!("settings-place-{index}").into_boxed_str());
        let row = cx
            .debug_bounds(name)
            .unwrap_or_else(|| panic!("no row for place {index}"));
        assert!(row.top() >= above.bottom() - px(0.5), "place {index}");
        assert!(row.size.height >= px(ROW_HEIGHT));
        above = row;
    }
    assert!(cx.debug_bounds("settings-place-4").is_none());
    // And the sentence that says what is in none of them.
    assert!(cx.debug_bounds("settings-places-note").is_some());
}

#[gpui::test]
fn an_installation_without_known_places_shows_no_empty_list(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open(cx, SettingsInfo::default());

    assert!(cx.debug_bounds("settings-place-0").is_none());
    assert!(cx.debug_bounds("settings-places-note").is_none());
}

#[test]
fn every_place_says_in_both_languages_what_is_kept_there() {
    let kinds = [
        PlaceKind::Layout,
        PlaceKind::Profiles,
        PlaceKind::TmuxSocket,
        PlaceKind::SshSockets,
        PlaceKind::ControlSocket,
        PlaceKind::AuditLog,
    ];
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
}
