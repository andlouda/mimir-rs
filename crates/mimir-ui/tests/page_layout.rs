//! The layout all full pages share, looked at on the page "AI" (a list of
//! tools) and on the settings page (rows and a list of places): at each
//! step of width nothing runs past the edge or over something else, the
//! text keeps to its measure, two entries of a list stand apart, and the
//! list of the sections leads where it says.
//!
//! Where things are comes from where the pages say their parts are, never
//! from fixed pixel values.

use std::path::PathBuf;

use gpui::{
    div, prelude::*, px, size, Bounds, Context, Entity, Modifiers, Pixels, TestAppContext,
    VisualContext, VisualTestContext, Window,
};
use mimir_proto::control::Level;
use mimir_ui::ai_page::{self, level_tools, AiPage, AiPageEvent, AiState};
use mimir_ui::page::WIDE_FROM;
use mimir_ui::page_layout::{
    in_short, WidthStep, CONTENT_WIDTH, ENTRY_GAP, MEDIUM_FROM, READING_WIDTH, SECTIONS_FROM,
    SECTION_GAP,
};
use mimir_ui::settings_page::{self, Place, PlaceKind, SettingsInfo, SettingsPage};
use mimir_ui::theme::{self, TextSize, PAD};

/// Tall enough for either page at any width.
const TALL: f32 = 40000.;
/// A window that shows a part of a page.
const LOW: f32 = 500.;

/// The narrowest page of each step at this scale, and one far wider than
/// everything on it.
fn widths(scale: f32) -> [(f32, WidthStep); 5] {
    [
        (320. * scale, WidthStep::Narrow),
        (MEDIUM_FROM * scale + 1., WidthStep::Medium),
        (SECTIONS_FROM * scale + 1., WidthStep::Wide),
        (WIDE_FROM * scale + 1., WidthStep::VeryWide),
        (3. * WIDE_FROM, WidthStep::VeryWide),
    ]
}

fn if_any(cx: &mut VisualTestContext, name: &str) -> Option<Bounds<Pixels>> {
    // `debug_bounds` wants a name that lives as long as the program.
    let name: &'static str = Box::leak(name.to_owned().into_boxed_str());
    cx.debug_bounds(name)
}

fn bounds(cx: &mut VisualTestContext, name: &str) -> Bounds<Pixels> {
    if_any(cx, name).unwrap_or_else(|| panic!("{name} is not painted"))
}

fn resize(cx: &mut VisualTestContext, width: f32, height: f32) {
    cx.simulate_resize(size(px(width), px(height)));
    cx.run_until_parked();
}

fn set_text_size(cx: &mut VisualTestContext, pixels: u32) -> f32 {
    let text_size = TextSize::from_pixels(pixels).expect("a step");
    cx.update(|window, _| theme::apply_text_size(text_size, window));
    cx.run_until_parked();
    cx.update(|window, _| theme::scale(window))
}

fn open_ai(cx: &mut TestAppContext) -> (Entity<AiPage>, &mut VisualTestContext) {
    cx.update(ai_page::init);
    cx.add_window_view(|_window, cx| AiPage::new(AiState::default(), cx))
}

fn open_settings(cx: &mut TestAppContext) -> (Entity<SettingsPage>, &mut VisualTestContext) {
    let place = |kind, path: &str| Place {
        kind,
        path: PathBuf::from(path),
    };
    let info = SettingsInfo {
        file: Some(PathBuf::from("/home/user/.config/mimir-rs/settings")),
        places: vec![
            place(PlaceKind::Vault, "/home/user/.local/share/mimir-rs/vault"),
            place(PlaceKind::Record, "/home/user/.local/share/mimir-rs/record"),
            place(PlaceKind::TmuxSocket, "/tmp/tmux-1000/mimir"),
        ],
        ..SettingsInfo::default()
    };
    cx.update(settings_page::init);
    cx.add_window_view(|_window, cx| SettingsPage::new(info, cx))
}

/// What the owner saw: the description of `list_panes` ran straight into
/// `read_pane`. Fails without the gap between the entries of a list.
#[gpui::test]
fn two_tools_stand_apart_at_every_width(cx: &mut TestAppContext) {
    let (_page, cx) = open_ai(cx);
    for pixels in [14, 20] {
        let scale = set_text_size(cx, pixels);
        for (width, step) in widths(scale) {
            resize(cx, width, TALL);
            let at = format!("{step:?}, {width} wide, size {pixels}");
            let main = bounds(cx, "ai-main");
            for level in Level::ALL {
                let of = format!("ai-level-{}-tool", level.number());
                let entries: Vec<Bounds<Pixels>> = (0..level_tools(level).len())
                    .map(|index| bounds(cx, &format!("{of}-{index}-entry")))
                    .collect();
                for (index, entry) in entries.iter().enumerate() {
                    let name = bounds(cx, &format!("{of}-{index}"));
                    let words = bounds(cx, &format!("{of}-{index}-words"));
                    let apart = words.left() >= name.right() || words.top() >= name.bottom();
                    assert!(apart, "{at}: {name:?} over {words:?}");
                    // Everything of an entry is inside it, and it in the page.
                    let last = name.bottom().max(words.bottom());
                    assert!(last <= entry.bottom() + px(0.5), "{at}: {entry:?}");
                    assert!(
                        entry.left() >= main.left() && entry.right() <= main.right() + px(0.5),
                        "{at}: {entry:?} in {main:?}"
                    );
                }
                for pair in entries.windows(2) {
                    let gap = f32::from(pair[1].top() - pair[0].bottom());
                    assert!(
                        (gap - ENTRY_GAP * scale).abs() < 1.5,
                        "{at}: a gap of {gap}"
                    );
                }
            }
        }
    }
}

/// Fails when the text grows with the window again, or when a step puts
/// something beside the content that has no room there.
#[gpui::test]
fn the_text_keeps_to_its_measure_and_nothing_stands_over_it(cx: &mut TestAppContext) {
    let (_page, cx) = open_settings(cx);
    for pixels in [14, 20] {
        let scale = set_text_size(cx, pixels);
        for (width, step) in widths(scale) {
            resize(cx, width, TALL);
            let at = format!("{step:?}, {width} wide, size {pixels}");
            let main = bounds(cx, "settings-main");
            assert!(
                f32::from(main.size.width) <= (CONTENT_WIDTH + 4. * PAD) * scale + 1.,
                "{at}: {main:?}"
            );
            let mut edge = main.right();
            for (name, there) in [
                ("settings-sections", step.sections_beside()),
                ("settings-rail", step.notes_beside()),
            ] {
                let part = if_any(cx, name);
                assert_eq!(part.is_some(), there, "{at}: {name}");
                if let Some(part) = part {
                    assert!(part.left() >= edge - px(0.5), "{at}: {name} {part:?}");
                    assert!(part.right() <= px(width) + px(0.5), "{at}: {name} {part:?}");
                    edge = part.right();
                }
            }
            let bar = if_any(cx, "settings-section-bar");
            assert_eq!(bar.is_some(), !step.sections_beside(), "{at}");
            if let Some(bar) = bar {
                assert!(bar.bottom() <= main.top() + px(0.5), "{at}: {bar:?}");
            }

            let places: Vec<Bounds<Pixels>> = (0..3)
                .map(|index| bounds(cx, &format!("settings-place-{index}")))
                .collect();
            for place in &places {
                assert!(
                    place.left() >= main.left() && place.right() <= main.right() + px(0.5),
                    "{at}: {place:?} in {main:?}"
                );
            }
            for pair in places.windows(2) {
                let gap = f32::from(pair[1].top() - pair[0].bottom());
                assert!(
                    (gap - ENTRY_GAP * scale).abs() < 1.5,
                    "{at}: a gap of {gap}"
                );
            }
            if !step.notes_beside() {
                let notes = bounds(cx, "settings-notes");
                assert!(
                    f32::from(notes.size.width) <= READING_WIDTH * scale + 1.,
                    "{at}: {notes:?}"
                );
                assert!(notes.top() >= places[2].bottom(), "{at}");
            }
            // More room above a section than between two entries.
            let notices = bounds(cx, "settings-notices");
            let started = bounds(cx, "settings-started-with");
            assert!(started.top() - places[2].bottom() >= px(SECTION_GAP * scale - 1.));
            assert!(notices.top() > started.bottom(), "{at}");
        }
    }
}

/// Holds a page with something else beside it, as the window does.
struct Beside {
    page: Entity<SettingsPage>,
    taken: f32,
}

impl Render for Beside {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .child(div().w(px(self.taken)).flex_none().h_full())
            .child(div().flex_1().min_w_0().h_full().child(self.page.clone()))
    }
}

/// Fails when a page goes by the width of the window: beside a sidebar or a
/// panel it has less.
#[gpui::test]
fn the_step_is_that_of_the_page_and_not_of_the_window(cx: &mut TestAppContext) {
    cx.update(settings_page::init);
    let (beside, cx) = cx.add_window_view(|_window, cx| Beside {
        page: cx.new(|cx| SettingsPage::new(SettingsInfo::default(), cx)),
        taken: 0.,
    });
    let window = WIDE_FROM + 100.;
    resize(cx, window, LOW);
    assert!(if_any(cx, "settings-rail").is_some());

    // The sidebar opens: the page is drawn once more for what is left.
    let set = |cx: &mut VisualTestContext, taken: f32| {
        beside.update(cx, |beside, cx| {
            beside.taken = taken;
            cx.notify();
        });
        cx.run_until_parked();
    };
    set(cx, 200.);
    assert!(if_any(cx, "settings-rail").is_none());
    assert!(if_any(cx, "settings-sections").is_some());
    set(cx, window - MEDIUM_FROM);
    assert!(if_any(cx, "settings-sections").is_none());
    assert!(if_any(cx, "settings-section-bar").is_some());

    // The window grows by what the page needs, and the sidebar stays.
    set(cx, 200.);
    resize(cx, WIDE_FROM + 200., LOW);
    assert!(if_any(cx, "settings-rail").is_some());
    set(cx, 0.);
    assert!(if_any(cx, "settings-rail").is_some());
}

/// A click in the list and the keys lead to a section, and the page says
/// which one is read.
#[gpui::test]
fn the_sections_are_reached_by_the_list_and_by_the_keys(cx: &mut TestAppContext) {
    let (page, cx) = open_settings(cx);
    resize(cx, WIDE_FROM + 100., LOW);
    let main = bounds(cx, "settings-main");
    let before = bounds(cx, "settings-started-with");
    assert!(before.top() >= main.bottom(), "far down: {before:?}");

    // Shortcuts, this installation, places, what it was started with.
    let mark = bounds(cx, "settings-sections-3");
    cx.simulate_click(mark.center(), Modifiers::none());
    let there = bounds(cx, "settings-started-with");
    assert!(
        there.top() >= main.top() && there.bottom() <= main.bottom(),
        "{there:?} in {main:?}"
    );

    cx.focus(&page);
    cx.simulate_keystrokes("ctrl-pagedown");
    let notices = bounds(cx, "settings-notices");
    assert!(
        notices.top() >= main.top() && notices.bottom() <= main.bottom(),
        "{notices:?} in {main:?}"
    );
    cx.simulate_keystrokes("ctrl-pageup");
    assert_eq!(bounds(cx, "settings-started-with"), there);
    // Before the first there is none: the page is at its top.
    cx.simulate_keystrokes("ctrl-pageup ctrl-pageup ctrl-pageup ctrl-pageup");
    assert_eq!(bounds(cx, "settings-started-with"), before);
}

/// Which section the bar names. The windows of the tests keep the names of a
/// frame no longer than that frame.
fn named_by_the_bar(cx: &mut VisualTestContext) -> Vec<usize> {
    (0..12)
        .filter(|at| if_any(cx, &format!("settings-section-bar-names-{at}")).is_some())
        .collect()
}

/// Found on 28 December 2026 in the built program: after a jump and a change
/// of the window's width the bar named the section before until the user
/// scrolled. Fails when a frame goes by where the sections were in the frame
/// before, and when the section the user went to is left out of sight.
#[gpui::test]
fn the_section_the_user_went_to_stays_when_the_window_changes(cx: &mut TestAppContext) {
    let (page, cx) = open_settings(cx);
    resize(cx, MEDIUM_FROM + 100., LOW);
    cx.focus(&page);
    cx.simulate_keystrokes("ctrl-pagedown ctrl-pagedown");
    cx.run_until_parked();
    assert_eq!(named_by_the_bar(cx), [2]);
    let at = |cx: &mut VisualTestContext| {
        let place = bounds(cx, "settings-place-0");
        f32::from(place.top() - bounds(cx, "settings-main").top())
    };
    let before = at(cx);
    for width in [420., MEDIUM_FROM + 200., 350., MEDIUM_FROM + 100.] {
        resize(cx, width, LOW);
        assert_eq!(named_by_the_bar(cx), [2], "{width} wide");
        let now = at(cx);
        assert!(
            (0. ..LOW / 2.).contains(&now),
            "{width} wide: {now}, before {before}"
        );
    }

    // Who scrolled reads another place: that is not taken from them, and the
    // bar names what is read there at once.
    let main = bounds(cx, "settings-main");
    cx.simulate_event(gpui::ScrollEvent {
        position: main.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(20000.))),
        ..Default::default()
    });
    cx.run_until_parked();
    assert_eq!(named_by_the_bar(cx), [0]);
    resize(cx, 420., LOW);
    assert_eq!(named_by_the_bar(cx), [0]);
}

/// Seen on 29 December 2026 in the built program, 640 wide with the largest
/// text: the words "Text size" stood over the sidebar, the bar named a section
/// "…", and what a shortcut does ran down the page one letter in each line.
#[gpui::test]
fn a_narrow_page_with_a_large_text_cuts_nothing(cx: &mut TestAppContext) {
    let (_page, cx) = open_settings(cx);
    let scale = set_text_size(cx, 20);
    resize(cx, 375., LOW);
    let band = bounds(cx, "settings-band");
    let sizes = bounds(cx, "settings-text-size");
    assert!(
        sizes.left() >= band.left() && sizes.right() <= band.right(),
        "{sizes:?} in {band:?}"
    );
    let first = bounds(cx, "settings-text-size-12");
    assert!(first.left() >= band.left(), "{first:?} in {band:?}");
    // Ten letters of the name of a section at least.
    let name = bounds(cx, "settings-section-bar-names-0");
    let letter = theme::INDENT * scale / 2.;
    assert!(f32::from(name.size.width) > 10. * letter, "{name:?}");
    let main = bounds(cx, "settings-main");
    let words = bounds(cx, "settings-shortcut-0-words");
    assert!(f32::from(words.size.width) > 10. * letter, "{words:?}");
    assert!(words.right() <= main.right(), "{words:?} in {main:?}");
}

/// After a jump Tab goes on from there, not from where the keyboard was.
#[gpui::test]
fn tab_goes_on_in_the_section_the_user_went_to(cx: &mut TestAppContext) {
    let (page, cx) = open_ai(cx);
    resize(cx, SECTIONS_FROM + 100., LOW);
    cx.focus(&page);
    let top = bounds(cx, "ai-access");
    // The second section: what a client may do.
    cx.simulate_keystrokes("ctrl-pagedown");
    let jumped = bounds(cx, "ai-access");
    assert!(jumped.top() < top.top(), "{jumped:?}, before {top:?}");
    cx.simulate_keystrokes("tab");
    let main = bounds(cx, "ai-main");
    // The first stop there: the no for all levels.
    let first = bounds(cx, "ai-levels-all-off");
    assert!(
        first.top() >= main.top() && first.bottom() <= main.bottom(),
        "{first:?} in {main:?}"
    );
    let access = bounds(cx, "ai-access");
    assert!(
        access.top() < main.top(),
        "{access:?}: Tab went to the start"
    );
    // One back is the main switch, in view again. It stood at the top of the
    // page before the one switch did (31 December 2026).
    cx.simulate_keystrokes("shift-tab");
    let access = bounds(cx, "ai-access");
    assert!(
        access.top() >= main.top() && access.bottom() <= main.bottom(),
        "{access:?} in {main:?}"
    );
}

/// Block U1. Fails when the keyboard stays on a switch that a jump scrolled
/// out of sight: Enter pressed it unseen.
#[gpui::test]
fn enter_after_a_jump_presses_nothing_that_was_left_behind(cx: &mut TestAppContext) {
    let (page, cx) = open_ai(cx);
    resize(cx, SECTIONS_FROM + 100., LOW);
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    cx.update(|_, cx| {
        let seen = seen.clone();
        cx.subscribe(&page, move |_, event: &AiPageEvent, _| {
            seen.borrow_mut().push(event.clone());
        })
        .detach();
    });
    let mut pressed = 0;
    for way in ["key", "list"] {
        // On the main switch, behind the one switch and the fold: Enter
        // presses it.
        cx.focus(&page);
        resize(cx, SECTIONS_FROM + 100., LOW);
        cx.simulate_keystrokes("ctrl-pageup ctrl-pageup ctrl-pageup ctrl-pageup ctrl-pageup");
        cx.simulate_keystrokes("tab tab tab enter");
        pressed += 1;
        assert_eq!(seen.borrow().len(), pressed, "{way}: {:?}", seen.borrow());
        if way == "key" {
            cx.simulate_keystrokes("ctrl-pagedown ctrl-pagedown");
        } else {
            let mark = bounds(cx, "ai-sections-2");
            cx.simulate_click(mark.center(), Modifiers::none());
        }
        cx.simulate_keystrokes("enter space");
        assert_eq!(seen.borrow().len(), pressed, "{way}: {:?}", seen.borrow());
    }
}

/// Every part "More" puts away, word for word as the English file has it: a
/// text's key and its hidden parts. A line stands here because somebody
/// read the part and found that it states no limit, no risk, no
/// consequence, nothing an AI client can or cannot do, nothing that is
/// lost and no file or kind of data the shown part does not name
/// (`docs/UI-SEITEN.md`). Do not add one to make the test pass: read it.
const READ_AND_ACCEPTED: [(&str, &str); 3] = [
    (
        "settings.place_layout",
        "Where the window stands is kept only if the window system tells: X11 does, Wayland does \
         not. The name of a session there is its id in the list of sessions.",
    ),
    (
        "settings.place_vault",
        "The directory is there once you set the vault up on the page “Vault”. attempts.json is \
         there only while the last master passwords typed were wrong, so that the wait before the \
         next try survives a restart; nothing of what was typed is in it.",
    ),
    (
        "settings.place_settings",
        "The text size, what panes run in and who draws the bar of the window are written by this \
         page, the time of the vault by the page “Vault” or a settings preset; rendering and \
         persistence you change by hand in their file, and that takes effect at the next start.",
    ),
];

/// The texts of a locale file with a mark in them: the key, and what stands
/// between the marks (every second part, as `page_layout::in_short` has it).
fn put_away(file: &str) -> Vec<(String, Vec<String>)> {
    file.lines()
        .filter(|line| line.contains('‖'))
        .map(|line| {
            let (key, text) = line.split_once(": ").expect("a text");
            let text = text.trim().trim_matches('"');
            let hidden = text.split('‖').skip(1).step_by(2);
            let hidden = hidden.map(|part| part.trim().to_owned()).collect();
            (key.to_owned(), hidden)
        })
        .collect()
}

/// Fails when a part is put away that nobody accepted, when an accepted one
/// was changed, and when one stands in the list that is not put away any
/// more.
#[test]
fn more_hides_only_what_was_read_and_accepted() {
    let mut hidden: Vec<(String, String)> = put_away(include_str!("../locales/en.yml"))
        .into_iter()
        .map(|(key, parts)| (key, parts.join(" ")))
        .collect();
    let mut accepted: Vec<(String, String)> = READ_AND_ACCEPTED
        .into_iter()
        .map(|(key, part)| (key.to_owned(), part.to_owned()))
        .collect();
    hidden.sort();
    accepted.sort();
    assert_eq!(hidden, accepted);
}

/// What says whose word counts, what a set does and what becomes of a file
/// that was not taken over stands there without a click (block U1b).
#[test]
fn a_limit_or_a_consequence_is_never_behind_more() {
    for key in [
        "ai.panes_what",
        "ai.seals_what",
        "ai.sets_what",
        "settings.place_claude",
        "settings.place_developer_mode",
        "settings.place_host_sessions",
        "settings.place_not_taken_over",
        "settings.place_pane_names",
    ] {
        for locale in ["de", "en"] {
            let text = mimir_ui::text(key, locale);
            assert_ne!(text, key, "{locale}: the text is missing");
            assert_eq!(in_short(&text), None, "{locale}: {key}");
        }
    }
    // What stays shown of the vault names every file and what is readable.
    for (locale, words) in [
        ("en", ["attempts.json", "head", "names of the files"]),
        ("de", ["attempts.json", "Kopf", "Namen der Dateien"]),
    ] {
        let shown = in_short(&mimir_ui::text("settings.place_vault", locale)).expect("it folds");
        for word in words {
            assert!(shown.contains(word), "{locale}, {word}: {shown}");
        }
    }
}

/// What "More" puts away is marked in the texts. Fails when a text is marked
/// that no page folds (the mark would be shown), when a mark is missing its
/// partner, or when the two languages put away different parts.
#[test]
fn both_languages_put_away_the_same_parts_and_only_where_a_page_folds() {
    let marked = |file: &str| -> Vec<(String, usize)> {
        file.lines()
            .filter(|line| line.contains('‖'))
            .map(|line| {
                let (key, text) = line.split_once(": ").expect("a text");
                (key.to_owned(), text.matches('‖').count())
            })
            .collect()
    };
    let german = marked(include_str!("../locales/de.yml"));
    assert_eq!(german, marked(include_str!("../locales/en.yml")));
    assert!(!german.is_empty());
    for (key, _) in german {
        let folds = ["ai.seals_what", "ai.sets_what"].contains(&key.as_str())
            || key.starts_with("settings.place_");
        assert!(folds, "{key}");
    }
}

/// What Mimir cannot protect is the last section of the settings page, with
/// every limit in sight and none behind "More" ("Bedrohungsmodell und
/// Grenzen").
#[gpui::test]
fn the_settings_end_with_what_mimir_cannot_protect(cx: &mut TestAppContext) {
    let (_page, cx) = open_settings(cx);
    resize(cx, WIDE_FROM + 100., TALL);
    let mut above = bounds(cx, "settings-notices");
    for row in [
        "settings-limits",
        "settings-limits-intro",
        "settings-limits-same-user",
        "settings-limits-input",
        "settings-limits-text",
        "settings-limits-vault",
    ] {
        let here = bounds(cx, row);
        assert!(here.top() >= above.bottom(), "{row}: {here:?}, {above:?}");
        above = here;
    }
}

/// The descriptions of the places are long: what matters stands there, the
/// button and the key show the rest and put it away again.
#[gpui::test]
fn more_shows_the_whole_text_and_less_puts_it_away(cx: &mut TestAppContext) {
    let (page, cx) = open_settings(cx);
    resize(cx, WIDE_FROM + 100., TALL);
    let short = bounds(cx, "settings-place-0").size.height;
    let button = bounds(cx, "settings-places-more");
    cx.simulate_click(button.center(), Modifiers::none());
    let whole = bounds(cx, "settings-place-0").size.height;
    assert!(whole > short, "{whole:?}, before {short:?}");

    cx.focus(&page);
    // All were short but this one: the key shows all, then none.
    cx.simulate_keystrokes("f1");
    assert_eq!(bounds(cx, "settings-place-0").size.height, whole);
    cx.simulate_keystrokes("f1");
    assert_eq!(bounds(cx, "settings-place-0").size.height, short);
}
