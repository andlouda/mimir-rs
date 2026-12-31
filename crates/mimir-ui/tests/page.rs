//! The looks the pages share: what can be said about them without a window,
//! and the band of a page in a window.

use gpui::{
    div, prelude::*, px, size, Bounds, Context, Pixels, TestAppContext, VisualTestContext, Window,
};
use mimir_ui::page::{self, key_pieces, Tone, BAND_HEIGHT};
use mimir_ui::theme::{
    self, m, TextSize, CONTROL_GAP, MONO_FONT, PAD, PAD_SMALL, ROW_HEIGHT, SIDEBAR_WIDTH,
    TEXT_LINE, TEXT_SIZE,
};

fn pieces(shortcut: &str) -> Vec<String> {
    key_pieces(shortcut)
}

#[test]
fn a_shortcut_is_shown_as_the_keys_to_press() {
    assert_eq!(pieces("Ctrl+Shift+D"), ["Ctrl", "Shift", "D"]);
    assert_eq!(pieces("Esc"), ["Esc"]);
    assert_eq!(pieces("Alt+1"), ["Alt", "1"]);
    // The names of the keys are those of the language.
    assert_eq!(pieces("Strg+Umschalt+D"), ["Strg", "Umschalt", "D"]);
    assert_eq!(pieces("Ctrl+Shift+\u{2190}"), ["Ctrl", "Shift", "\u{2190}"]);
}

#[test]
fn a_plus_where_a_key_is_expected_is_the_plus_key() {
    assert_eq!(pieces("Ctrl++"), ["Ctrl", "+"]);
    assert_eq!(pieces("+"), ["+"]);
    assert_eq!(pieces("Ctrl+,"), ["Ctrl", ","]);
    assert_eq!(pieces("Ctrl+++"), ["Ctrl", "+"]);
}

#[test]
fn nothing_makes_no_key() {
    assert_eq!(pieces(""), Vec::<String>::new());
    // A plus at the end joins nothing: the keys before it stand.
    assert_eq!(pieces("Ctrl+"), ["Ctrl"]);
}

// The band of a page, with the words of each page in both languages.
//
// A test cannot switch the language of the interface: every test of the
// program runs in one process. The band is therefore built here from the
// looks the pages use ([`page::band`], [`page::band_title`],
// [`page::button_look`]) with the words read from both files of
// translations, in the order and the groups the pages put them in.

/// What stands in a band after the name: groups of parts, each group laid
/// out like the views of the overview or the text sizes of the settings.
#[derive(Clone, Copy)]
enum Part {
    /// A button with the text of this key.
    Button(&'static str),
    /// A button with this text, the same in every language.
    Literal(&'static str),
    /// Words before buttons, as "Text size" before the sizes.
    Words(&'static str),
}

/// Every page with a band, by the key of its name and its actions.
const PAGES: [(&str, &[&[Part]]); 9] = [
    (
        "overview.title",
        &[
            &[
                Part::Button("overview.view_terminals"),
                Part::Button("overview.view_agents"),
            ],
            &[Part::Button("overview.sessions")],
            &[Part::Button("overview.back")],
        ],
    ),
    (
        "settings.title",
        &[
            &[
                Part::Words("settings.text_size"),
                Part::Literal("12"),
                Part::Literal("14"),
                Part::Literal("16"),
                Part::Literal("18"),
                Part::Literal("20"),
            ],
            &[Part::Button("settings.back")],
        ],
    ),
    (
        "audit.title",
        &[
            &[Part::Button("audit.again")],
            &[Part::Button("audit.back")],
        ],
    ),
    (
        "vault.title",
        &[&[Part::Button("vault.lock")], &[Part::Button("vault.back")]],
    ),
    (
        "hooks.title",
        &[
            &[Part::Button("hooks.again")],
            &[Part::Button("hooks.back")],
        ],
    ),
    (
        "ssh.title",
        &[&[Part::Button("ssh.new")], &[Part::Button("ssh.back")]],
    ),
    ("ai.title", &[&[Part::Button("ai.back")]]),
    ("inbox.title", &[&[Part::Button("inbox.close")]]),
    // The page of sessions (since 24 December 2026): its name, reading
    // again and the way back.
    (
        "sessions.title",
        &[
            &[Part::Button("sessions.again")],
            &[Part::Button("sessions.back")],
        ],
    ),
];

/// A band as a page builds it, in the type of the pages.
struct Band {
    title: String,
    /// Each part with its text and whether it is a button.
    groups: Vec<Vec<(String, bool)>>,
}

impl Render for Band {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let groups = self.groups.iter().enumerate().map(|(group, parts)| {
            div()
                .flex_none()
                // As the pages have it: a group wider than the band wraps.
                .max_w_full()
                .flex()
                .flex_wrap()
                .justify_end()
                .items_center()
                // Two controls of a group stand apart as the pages set it.
                .gap(m(CONTROL_GAP))
                .children(
                    parts
                        .iter()
                        .enumerate()
                        .map(move |(place, (text, button))| {
                            let part =
                                div().debug_selector(move || format!("part-{group}-{place}"));
                            if *button {
                                page::button_look(part, Tone::Plain, false)
                                    .child(text.clone())
                                    .into_any_element()
                            } else {
                                part.flex_none()
                                    .mr(m(PAD_SMALL))
                                    .whitespace_nowrap()
                                    .child(text.clone())
                                    .into_any_element()
                            }
                        }),
                )
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family(MONO_FONT)
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .child(
                page::band()
                    .debug_selector(|| "band".into())
                    .child(page::band_title(self.title.clone()).debug_selector(|| "title".into()))
                    .children(groups),
            )
    }
}

fn texts(groups: &[&[Part]], locale: &str) -> Vec<Vec<(String, bool)>> {
    groups
        .iter()
        .map(|parts| {
            parts
                .iter()
                .map(|part| match part {
                    Part::Button(key) => (mimir_ui::text(key, locale), true),
                    Part::Literal(text) => ((*text).to_owned(), true),
                    Part::Words(key) => (mimir_ui::text(key, locale), false),
                })
                .collect()
        })
        .collect()
}

fn bounds(cx: &mut VisualTestContext, name: &str) -> Bounds<Pixels> {
    let selector: &'static str = Box::leak(name.to_owned().into_boxed_str());
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{name} is not painted"))
}

/// How wide a text of so many characters is in the type of the pages at
/// this scale. The text system of the tests gives every character of the
/// terminal's type six tenths of the size of the type, as the real one
/// does within a hundredth.
fn text_width(text: &str, scale: f32) -> f32 {
    text.chars().count() as f32 * 0.6 * TEXT_SIZE * scale
}

/// Opens the band of a page in a window of this width at this text size.
fn open_band(
    cx: &mut TestAppContext,
    title: String,
    groups: Vec<Vec<(String, bool)>>,
    width: f32,
    text_size: u32,
) -> &mut VisualTestContext {
    let (_band, cx) = cx.add_window_view(|_window, _cx| Band { title, groups });
    let text_size = TextSize::from_pixels(text_size).expect("a step");
    cx.update(|window, _| theme::apply_text_size(text_size, window));
    cx.simulate_resize(size(px(width), px(400.)));
    cx.run_until_parked();
    cx
}

/// The window of a small laptop screen split in two, with the sidebar
/// shown: the room the page has.
const NARROW_ROOM: f32 = 640. - SIDEBAR_WIDTH;
/// A window of the usual size, with the sidebar shown.
const USUAL_ROOM: f32 = 1200. - SIDEBAR_WIDTH;

#[gpui::test]
fn the_name_of_every_page_stands_whole_in_a_narrow_window_in_both_languages(
    cx: &mut TestAppContext,
) {
    for (title_key, groups) in PAGES {
        for locale in ["de", "en"] {
            for text_size in [14, 20] {
                let title = mimir_ui::text(title_key, locale);
                let parts = texts(groups, locale);
                let cx = open_band(cx, title.clone(), parts.clone(), NARROW_ROOM, text_size);
                let scale = cx.update(|window, _| theme::scale(window));
                let at = format!("{title_key} ({locale}, size {text_size})");
                let band = bounds(cx, "band");
                assert!(band.left() >= px(0.) && band.right() <= px(NARROW_ROOM) + px(0.5));
                assert!(
                    f32::from(band.size.height) >= BAND_HEIGHT * scale - 0.5,
                    "{at}: {band:?}"
                );

                // The name is whole: at least as wide as its words.
                let name = bounds(cx, "title");
                assert!(
                    f32::from(name.size.width) >= text_width(&title, scale) - 0.5,
                    "{at}: the name \"{title}\" has {:?}",
                    name.size.width
                );
                assert!(name.left() >= band.left() && name.bottom() <= band.bottom());

                // Every part is whole, inside the band and beside or under
                // the name, never over it.
                for (group, texts) in parts.iter().enumerate() {
                    for (place, (text, button)) in texts.iter().enumerate() {
                        let part = bounds(cx, &format!("part-{group}-{place}"));
                        let frame = if *button { 2. * PAD * scale } else { 0. };
                        assert!(
                            f32::from(part.size.width) >= text_width(text, scale) + frame - 0.5,
                            "{at}: \"{text}\" is cut: {part:?}"
                        );
                        assert!(
                            part.left() >= band.left()
                                && part.right() <= band.right() + px(0.5)
                                && part.top() >= band.top()
                                && part.bottom() <= band.bottom() + px(0.5),
                            "{at}: \"{text}\" {part:?} lies beyond the band {band:?}"
                        );
                        let apart = part.left() >= name.right()
                            || part.top() >= name.bottom()
                            || part.bottom() <= name.top();
                        assert!(
                            apart,
                            "{at}: \"{text}\" {part:?} lies over the name {name:?}"
                        );
                    }
                }
            }
        }
    }
}

#[gpui::test]
fn in_a_window_of_the_usual_size_every_band_is_one_row_in_both_languages(cx: &mut TestAppContext) {
    for (title_key, groups) in PAGES {
        for locale in ["de", "en"] {
            let title = mimir_ui::text(title_key, locale);
            let cx = open_band(cx, title, texts(groups, locale), USUAL_ROOM, 14);
            let band = bounds(cx, "band");
            assert_eq!(band.size.height, px(BAND_HEIGHT), "{title_key} ({locale})");
        }
    }
}

// An action whose words are a phrase.

/// The longest words an action of the settings has, in a row of its own.
struct LongButton(String);

impl Render for LongButton {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let button = page::long_button_look(div(), Tone::Plain, false)
            .debug_selector(|| "button".into())
            .child(
                div()
                    .min_w_0()
                    .debug_selector(|| "words".into())
                    .child(self.0.clone()),
            );
        div()
            .size_full()
            .font_family(MONO_FONT)
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .child(div().flex().flex_wrap().child(button))
    }
}

/// Fails when the words of an action are cut or run past the edge at a large
/// text in a narrow window: they take another line, inside the frame. With
/// room it is as high as every other action.
#[gpui::test]
fn a_long_action_takes_another_line_and_is_never_cut(cx: &mut TestAppContext) {
    for key in ["preset.apply_asks_many", "settings.copy_profiles_button"] {
        for locale in ["de", "en"] {
            for (width, text_size) in [(USUAL_ROOM, 14), (NARROW_ROOM, 20), (300., 20)] {
                let label = mimir_ui::text(key, locale);
                let (_button, cx) = cx.add_window_view(|_, _| LongButton(label.clone()));
                let text_size = TextSize::from_pixels(text_size).expect("a step");
                cx.update(|window, _| theme::apply_text_size(text_size, window));
                cx.simulate_resize(size(px(width), px(400.)));
                cx.run_until_parked();
                let scale = cx.update(|window, _| theme::scale(window));
                let at = format!("{key} ({locale}) in {width} at {scale}");
                let (button, words) = (bounds(cx, "button"), bounds(cx, "words"));
                assert!(button.right() <= px(width) + px(0.5), "{at}: {button:?}");
                assert!(
                    words.top() >= button.top() && words.bottom() <= button.bottom(),
                    "{at}: {words:?} in {button:?}"
                );
                let whole = f32::from(words.size.width) >= text_width(&label, scale) - 1.;
                let lines = f32::from(words.size.height) / (TEXT_LINE * scale);
                assert!(whole || lines > 1.5, "{at} is cut: {words:?}");
                if width == USUAL_ROOM {
                    assert!(whole, "{at}: {words:?}");
                    let height = f32::from(button.size.height);
                    assert!((height - ROW_HEIGHT * scale).abs() < 1., "{at}: {height}");
                }
            }
        }
    }
}

// A row of a form in a window that is wide or narrow.

/// A row of a form as the pages build it: a name of 15 cells, and as value
/// a field of 40 cells with a button beside it.
struct FormRow;

impl Render for FormRow {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let name = div()
            .w(m(theme::INDENT * 15.))
            .debug_selector(|| "name".into())
            .child("Passphrase");
        let field = div()
            .w(m(theme::INDENT * 20.))
            .max_w_full()
            .h(m(TEXT_LINE))
            .debug_selector(|| "field".into());
        let button = page::button_look(div(), Tone::Plain, false)
            .debug_selector(|| "button".into())
            .child("Open the vault");
        let value = div()
            .debug_selector(|| "value".into())
            .child(page::beside().child(field).child(button));
        div()
            .size_full()
            .font_family(MONO_FONT)
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .px(m(PAD))
            .child(page::form_row(name, value))
    }
}

fn open_form_row(cx: &mut TestAppContext, width: f32, text_size: u32) -> &mut VisualTestContext {
    let (_row, cx) = cx.add_window_view(|_window, _cx| FormRow);
    let text_size = TextSize::from_pixels(text_size).expect("a step");
    cx.update(|window, _| theme::apply_text_size(text_size, window));
    cx.simulate_resize(size(px(width), px(400.)));
    cx.run_until_parked();
    cx
}

#[gpui::test]
fn a_form_row_keeps_its_value_beside_the_name_where_there_is_room(cx: &mut TestAppContext) {
    let cx = open_form_row(cx, USUAL_ROOM, 14);
    let (name, value) = (bounds(cx, "name"), bounds(cx, "value"));
    assert_eq!(value.top(), name.top(), "{name:?} {value:?}");
    assert!(value.left() >= name.right(), "{name:?} {value:?}");
    // Field and button on one line.
    let (field, button) = (bounds(cx, "field"), bounds(cx, "button"));
    assert!(button.left() >= field.right(), "{field:?} {button:?}");
}

#[gpui::test]
fn a_form_row_puts_its_value_under_the_name_where_it_would_be_squeezed(cx: &mut TestAppContext) {
    for text_size in [14, 20] {
        let cx = open_form_row(cx, NARROW_ROOM, text_size);
        let at = format!("size {text_size}");
        let (name, value) = (bounds(cx, "name"), bounds(cx, "value"));
        let (field, button) = (bounds(cx, "field"), bounds(cx, "button"));
        // Nothing runs past the edge of the room, and nothing is squeezed.
        for (what, part) in [("value", value), ("field", field), ("button", button)] {
            assert!(
                part.right() <= px(NARROW_ROOM) + px(0.5),
                "{at}: the {what} runs past the edge: {part:?}"
            );
        }
        // A name of 30 cells and 32 cells of value are more than the room.
        assert!(
            value.top() >= name.bottom() - px(0.5),
            "{at}: {name:?} {value:?}"
        );
        // The button is whole: at least as wide as its words.
        let scale = cx.update(|window, _| theme::scale(window));
        assert!(
            f32::from(button.size.width) >= text_width("Open the vault", scale) - 0.5,
            "{at}: {button:?}"
        );
    }
}
