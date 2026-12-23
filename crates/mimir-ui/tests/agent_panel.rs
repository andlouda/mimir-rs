//! The agent panel: what its plain functions say, and how the panel behaves
//! under simulated input without a window.
//!
//! Things are found by the names the panel gives them and clicked where it
//! says they are, never at fixed pixel values: the test platform has stub
//! font metrics. What the fixed line shows is read from the panel, which
//! paints from the same value. The tests run in English.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    div, point, prelude::*, px, rgb, size, Bounds, ClipboardItem, Entity, Hsla, Modifiers,
    MouseButton, Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext,
    Window,
};
use mimir_proto::WaitsFor;
use mimir_term::{Reference, ReferenceSign};
use mimir_ui::agent_panel::{
    self, answer_links, answer_links_with_remote, cleaned, is_web_link, names_another_address,
    names_references, reference_address, shown_state, skipped_text, state_mark, state_words,
    turn_time, typed, web_addresses, AgentPanel, AgentPanelEvent, PanelContent, PanelPart,
    PanelState, PanelTurn, MOST_TARGET, REPLACEMENT, SAID_FOR, TYPED_COLUMNS, TYPED_LINES,
};
use mimir_ui::markdown::{DocPoint, Document, MarkdownView, COPIED_FOR};
use mimir_ui::sidebar::Manager;
use mimir_ui::theme::{FAILED, TEXT, TEXT_LINE, WAITING, WAITING_SURFACE};

type Events = Rc<RefCell<Vec<AgentPanelEvent>>>;

const DOCS: &str = "https://example.org/vte";
const RUN: &str = "https://ci.example.org/run/7";

/// How wide the panel is in these tests unless a test says otherwise, how
/// wide the window around it, and how high both are. The window is wider
/// than the panel, as in the program, so that a test can tell what is
/// painted beside the panel.
const PANEL: f32 = 420.;
const WINDOW: f32 = 1300.;
const HEIGHT: f32 = 600.;

/// What stands around the panel in these tests: a window in which the
/// panel has the right edge and a width of its own, as in the program.
struct Host {
    panel: Entity<AgentPanel>,
    width: f32,
}

impl Render for Host {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .child(div().flex_1().min_w_0())
            .child(
                div()
                    .w(px(self.width))
                    .h_full()
                    .flex_none()
                    .child(self.panel.clone()),
            )
    }
}

/// A window with the panel at its right edge. The keyboard is nowhere until
/// a test gives it to the panel.
fn open_in_host(
    cx: &mut TestAppContext,
) -> (
    Entity<Host>,
    Entity<AgentPanel>,
    &mut VisualTestContext,
    Events,
) {
    cx.update(agent_panel::init);
    let (host, cx) = cx.add_window_view(|_window, cx| Host {
        panel: cx.new(AgentPanel::new),
        width: PANEL,
    });
    let panel = host.read_with(cx, |host, _| host.panel.clone());
    let events = Events::default();
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&panel, move |_, event: &AgentPanelEvent, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
    });
    cx.simulate_resize(size(px(WINDOW), px(HEIGHT)));
    (host, panel, cx, events)
}

fn open(cx: &mut TestAppContext) -> (Entity<AgentPanel>, &mut VisualTestContext, Events) {
    let (_host, panel, cx, events) = open_in_host(cx);
    (panel, cx, events)
}

fn user(text: &str) -> PanelTurn {
    PanelTurn {
        from_user: true,
        time_ms: None,
        parts: vec![PanelPart::Text(text.to_owned())],
    }
}

fn agent(parts: Vec<PanelPart>) -> PanelTurn {
    PanelTurn {
        from_user: false,
        time_ms: None,
        parts,
    }
}

fn text(markdown: &str) -> PanelPart {
    PanelPart::Text(markdown.to_owned())
}

fn tool(name: &str, on: &str) -> PanelPart {
    PanelPart::Tool {
        name: name.to_owned(),
        on: on.to_owned(),
    }
}

/// A turn in which the agent says this and nothing else.
fn says(markdown: &str) -> PanelTurn {
    agent(vec![text(markdown)])
}

/// A session of Claude Code on a host, with these turns.
fn session(turns: Vec<PanelTurn>) -> PanelContent {
    PanelContent {
        agent: "Claude Code".to_owned(),
        place: "build-host ~/src/project".to_owned(),
        state: PanelState::Working,
        turns,
        skipped: 0,
    }
}

/// A session in which the user asked once and the agent answered this.
fn answer(markdown: &str) -> PanelContent {
    session(vec![user("What is wrong with the parser?"), says(markdown)])
}

/// A session long enough to scroll: this many pairs of a question and an
/// answer, each answer with its number in it.
fn long(pairs: usize) -> PanelContent {
    let mut turns = Vec::with_capacity(2 * pairs);
    for number in 0..pairs {
        turns.push(user(&format!("Question {number}")));
        turns.push(says(&format!("Answer {number} of the agent.")));
    }
    session(turns)
}

/// Does what the owner does when the session has something new.
fn show(panel: &Entity<AgentPanel>, cx: &mut VisualTestContext, content: PanelContent) {
    panel.update(cx, |panel, cx| panel.set_content(Some(content), cx));
    cx.run_until_parked();
}

/// Where the thing with this name was painted, if it was.
fn bounds_if_any(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    // `debug_bounds` wants a name that lives as long as the program.
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(selector)
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    bounds_if_any(cx, selector).unwrap_or_else(|| panic!("the panel shows no {selector}"))
}

fn shown(cx: &mut VisualTestContext, selector: &str) -> bool {
    bounds_if_any(cx, selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let middle = bounds(cx, selector).center();
    cx.simulate_click(middle, Modifiers::none());
}

/// Moves the pointer onto the thing with this name, no button held.
fn point_at(cx: &mut VisualTestContext, selector: &str) {
    let middle = bounds(cx, selector).center();
    cx.simulate_mouse_move(middle, None::<MouseButton>, Modifiers::none());
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

fn target(panel: &Entity<AgentPanel>, cx: &mut VisualTestContext) -> Option<String> {
    panel.read_with(cx, |panel, _| panel.target().map(str::to_owned))
}

fn links(panel: &Entity<AgentPanel>, cx: &mut VisualTestContext) -> Vec<String> {
    panel.read_with(cx, |panel, _| panel.links())
}

fn follows(panel: &Entity<AgentPanel>, cx: &mut VisualTestContext) -> bool {
    panel.read_with(cx, |panel, _| panel.follows_newest())
}

/// The view that shows a text of the agent.
fn view_of(
    panel: &Entity<AgentPanel>,
    cx: &mut VisualTestContext,
    turn: usize,
    part: usize,
) -> Entity<MarkdownView> {
    panel
        .read_with(cx, |panel, _| panel.answer_view(turn, part))
        .unwrap_or_else(|| panic!("turn {turn} has no text laid out at part {part}"))
}

/// The left edge of the character that begins at `index` of a block of a
/// text, in the middle of its line.
fn left_edge(
    view: &Entity<MarkdownView>,
    cx: &mut VisualTestContext,
    block: usize,
    index: usize,
) -> Point<Pixels> {
    view.read_with(cx, |view, _| view.position_of(DocPoint::new(block, index)))
        .expect("the block was laid out")
}

/// The middle of the first character of `word` in a block of a text. The
/// texts of these tests are ASCII where they are clicked.
fn middle_of(
    view: &Entity<MarkdownView>,
    cx: &mut VisualTestContext,
    block: usize,
    word: &str,
) -> Point<Pixels> {
    let index = view.read_with(cx, |view, _| {
        view.document().blocks()[block]
            .text
            .find(word)
            .unwrap_or_else(|| panic!("block {block} does not say {word}"))
    });
    let left = left_edge(view, cx, block, index);
    let right = left_edge(view, cx, block, index + 1);
    assert_eq!(left.y, right.y, "the character is not at the end of a line");
    point(left.x + (right.x - left.x) / 2., left.y)
}

/// Turns the wheel over the turns: up (towards older turns) by this many
/// pixels, or down if it is negative.
fn wheel(cx: &mut VisualTestContext, up: f32) {
    let position = bounds(cx, "agent-panel-turns").center();
    cx.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), px(up))),
        ..Default::default()
    });
}

/// Whether the thing with this name has the frame of the keyboard: a frame
/// in the colour of text, painted where the thing is. (The window sets a
/// frame on whole device pixels, so the place may differ by a part of a
/// pixel.)
fn outlined(cx: &mut VisualTestContext, selector: &str) -> bool {
    let Some(place) = bounds_if_any(cx, selector) else {
        return false;
    };
    let left = f32::from(place.left());
    let top = f32::from(place.top());
    let colour: Hsla = rgb(TEXT).into();
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window.painted_quads().iter().any(|quad| {
            quad.border_color == colour
                && quad.border_widths.top.0 > 0.
                && (quad.bounds.origin.x.0 / scale - left).abs() < 1.
                && (quad.bounds.origin.y.0 / scale - top).abs() < 1.
        })
    })
}

/// How many areas of this colour were painted. GPUI paints an area with
/// round corners as several quads of the same bounds, each cut down to a
/// part of it: the area counts once.
fn lit(cx: &mut VisualTestContext, colour: u32) -> usize {
    let colour: Hsla = rgb(colour).into();
    let mut areas = Vec::new();
    for quad in cx
        .update(|window, _| window.painted_quads())
        .iter()
        .filter(|quad| quad.background.as_solid() == Some(colour))
    {
        if !areas.contains(&quad.bounds) {
            areas.push(quad.bounds);
        }
    }
    areas.len()
}

/// Whether two lengths are the same but for rounding to device pixels.
fn near(a: Pixels, b: Pixels) -> bool {
    (f32::from(a) - f32::from(b)).abs() < 1.
}

/// Whether the first thing was painted wholly inside the second.
fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    inner.left() >= outer.left() - px(0.5)
        && inner.right() <= outer.right() + px(0.5)
        && inner.top() >= outer.top() - px(0.5)
        && inner.bottom() <= outer.bottom() + px(0.5)
}

/// The turns that were painted, of the first `count` turns.
fn painted_turns(cx: &mut VisualTestContext, count: usize) -> Vec<usize> {
    (0..count)
        .filter(|turn| shown(cx, &format!("agent-panel-turn-{turn}")))
        .collect()
}

/// Holds that nothing was painted beside the panel: every rectangle of the
/// frame, cut to what shows of it, lies inside the panel.
fn assert_nothing_beside_the_panel(cx: &mut VisualTestContext) {
    let panel = bounds(cx, "agent-panel");
    cx.update(|window, _| {
        let scale = window.scale_factor();
        for quad in window.painted_quads() {
            let seen = quad.bounds.intersect(&quad.content_mask.bounds);
            if seen.size.width.0 <= 0. || seen.size.height.0 <= 0. {
                continue;
            }
            let left = seen.origin.x.0 / scale;
            let top = seen.origin.y.0 / scale;
            let right = left + seen.size.width.0 / scale;
            let bottom = top + seen.size.height.0 / scale;
            assert!(
                left >= f32::from(panel.left()) - 0.5
                    && right <= f32::from(panel.right()) + 0.5
                    && top >= f32::from(panel.top()) - 0.5
                    && bottom <= f32::from(panel.bottom()) + 0.5,
                "a rectangle from {left},{top} to {right},{bottom} is not inside {panel:?}"
            );
        }
    });
}

// The plain functions.

#[test]
fn only_plain_addresses_on_the_web_may_leave_the_panel() {
    for url in [
        "https://example.org",
        "http://example.org/a?b=c#d",
        "https://example.org:8443/x",
        "http://localhost:3000",
        "https://127.0.0.1/",
        "http://[::1]:8080/",
        "https://github.com/@someone",
        "https://de.wikipedia.org/wiki/M%C3%BCnchen",
        "https://de.wikipedia.org/wiki/M\u{fc}nchen",
        DOCS,
        RUN,
    ] {
        assert!(is_web_link(url), "{url}");
    }
}

#[test]
fn other_schemes_do_not_leave_the_panel() {
    for url in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "ssh://example.org",
        "data:text/html,<script>alert(1)</script>",
        "mailto:someone@example.org",
        "ftp://example.org/file",
        "vscode://file/etc/passwd",
        "x-https://example.org",
        "httpss://example.org",
        "https:example.org",
        "//example.org",
        "example.org",
        "#anchor",
        "",
    ] {
        assert!(!is_web_link(url), "{url}");
    }
}

#[test]
fn a_scheme_in_capitals_or_behind_blanks_is_refused() {
    for url in [
        "HTTPS://example.org",
        "Https://example.org",
        "JavaScript:alert(1)",
        "FILE:///etc/passwd",
        " https://example.org",
        "  javascript:alert(1)",
        "\thttps://example.org",
        "\nhttps://example.org",
        "\u{a0}https://example.org",
        "\u{feff}https://example.org",
    ] {
        assert!(!is_web_link(url), "{url:?}");
    }
}

#[test]
fn an_address_that_could_mislead_is_refused() {
    for url in [
        // No host.
        "https://",
        "https:///etc/passwd",
        "http://?query",
        // The host is what stands behind the user and the password.
        "https://example.org@evil.example",
        "https://user:secret@example.org/",
        "https://example.org\\@evil.example",
        // Blanks, line breaks and other control characters.
        "https://example.org/a b",
        "https://example.org/a\nb",
        "https://example.org/\u{7}",
        "https://example.org/\u{1b}[31m",
        // What does not show or turns the writing around, and the sign
        // the panel puts in the place of such a character.
        "https://example.org/\u{200b}",
        "https://exa\u{202e}mple.org",
        "https://example.org/\u{fffd}",
        // Letters of another script that look like these ones.
        "https://ex\u{430}mple.org",
        "https://m\u{fc}nchen.example",
    ] {
        assert!(!is_web_link(url), "{url:?}");
    }
}

#[test]
fn an_address_too_long_to_be_read_is_refused() {
    let start = "https://example.org/";
    let fits = format!("{start}{}", "a".repeat(MOST_TARGET - start.len()));
    assert_eq!(fits.len(), MOST_TARGET);
    assert!(is_web_link(&fits));
    assert!(!is_web_link(&format!("{fits}a")));
}

fn texts<'a>(text: &'a str, ranges: &[Range<usize>]) -> Vec<&'a str> {
    ranges.iter().map(|range| &text[range.clone()]).collect()
}

#[test]
fn an_address_written_out_ends_before_the_punctuation_of_the_sentence() {
    let found = |text: &'static str| texts(text, &web_addresses(text));
    assert_eq!(
        found("See https://example.org/a."),
        ["https://example.org/a"]
    );
    assert_eq!(found("(https://example.org/a)"), ["https://example.org/a"]);
    assert_eq!(
        found("https://a.example, http://b.example; done"),
        ["https://a.example", "http://b.example"]
    );
    assert_eq!(found("<https://example.org>"), ["https://example.org"]);
    assert_eq!(
        found("\"https://example.org/x\"!"),
        ["https://example.org/x"]
    );
    // A bracket that was opened inside the address belongs to it.
    assert_eq!(
        found("https://en.wikipedia.org/wiki/Rust_(programming_language)"),
        ["https://en.wikipedia.org/wiki/Rust_(programming_language)"]
    );
    assert_eq!(
        found("(https://en.wikipedia.org/wiki/Rust_(programming_language))."),
        ["https://en.wikipedia.org/wiki/Rust_(programming_language)"]
    );
}

#[test]
fn what_is_no_address_is_not_found() {
    for text in [
        "",
        "http",
        "https://",
        "http://.",
        "the http protocol",
        "xhttps://example.org",
        "HTTPS://EXAMPLE.ORG",
        "ftp://example.org",
    ] {
        let found = web_addresses(text);
        assert!(found.is_empty(), "{text}: {found:?}");
    }
}

/// The links of an answer as (block, shown words, where it leads).
fn links_of(markdown: &str) -> Vec<(usize, String, String)> {
    let document = Document::parse(markdown);
    answer_links(&document)
        .into_iter()
        .map(|link| {
            let words = &document.blocks()[link.block].text;
            (link.block, words[link.range].to_owned(), link.url)
        })
        .collect()
}

fn link(block: usize, words: &str, url: &str) -> (usize, String, String) {
    (block, words.to_owned(), url.to_owned())
}

#[test]
fn the_links_of_an_answer_are_its_web_links_and_its_written_out_addresses() {
    let markdown = "# Notes\n\n\
        The run is at https://ci.example.org/run/7, see [the docs](https://example.org/vte)\n\
        and <https://example.org/b>.\n";
    // In the order they are read, whatever kind they are.
    assert_eq!(
        links_of(markdown),
        vec![
            link(1, RUN, RUN),
            link(1, "the docs", DOCS),
            link(1, "https://example.org/b", "https://example.org/b"),
        ]
    );
}

#[test]
fn a_link_that_does_not_lead_to_the_web_is_no_link_whatever_its_words_say() {
    let markdown = "[run](javascript:alert(1)) [open](file:///etc/passwd) \
        [shell](ssh://host.example/) <mailto:someone@example.org> \
        [up](HTTPS://example.org) [here](#anchor)";
    assert!(links_of(markdown).is_empty(), "{:?}", links_of(markdown));

    // Words that are an address on the web do not make a link of it: what
    // the answer wrote as a link is judged by where it leads.
    for markdown in [
        "[https://example.org/safe](javascript:alert(1))",
        "[https://example.org/safe](file:///etc/passwd)",
        "Open [see https://example.org/safe here](ssh://host.example/) now.",
    ] {
        assert!(links_of(markdown).is_empty(), "{markdown}");
    }
}

#[test]
fn a_code_block_keeps_its_addresses_as_text_and_code_in_a_line_does_not() {
    let markdown = "Open `http://localhost:3000` now.\n\n\
        ```\ncurl https://example.org/in-code\n```\n";
    assert_eq!(
        links_of(markdown),
        vec![link(0, "http://localhost:3000", "http://localhost:3000")]
    );
}

#[test]
fn words_that_name_another_address_are_told_apart() {
    assert!(names_another_address(
        "https://example.org/safe",
        "https://example.net/other"
    ));
    assert!(names_another_address(
        "see https://example.org/safe",
        "https://example.net/other"
    ));
    // The same address, with or without the slash at its end.
    assert!(!names_another_address(DOCS, DOCS));
    assert!(!names_another_address(
        "https://example.org",
        "https://example.org/"
    ));
    // Words that are no address say nothing about one.
    assert!(!names_another_address("the docs", DOCS));
    assert!(!names_another_address("example.org", DOCS));
    assert!(!names_another_address("", DOCS));
}

#[test]
fn a_character_that_does_not_show_never_reaches_the_text() {
    // An escape sequence, a bell, a character without width and one that
    // turns the writing around.
    let clean = cleaned("a\u{1b}[31mred\u{7} b\u{200b}c \u{202e}d");
    assert_eq!(
        clean,
        format!("a{REPLACEMENT}[31mred{REPLACEMENT} b{REPLACEMENT}c {REPLACEMENT}d")
    );
    for text in ["\u{0}", "\u{8}", "\u{7f}", "\u{9b}", "\u{feff}", "\r"] {
        assert_eq!(cleaned(text), REPLACEMENT.to_string(), "{text:?}");
    }
    // Of the kinds the list did not have: a selector that shows nothing,
    // a filler, music, the supplement of selectors.
    for text in ["\u{fe00}", "\u{34f}", "\u{1d173}", "\u{e0100}"] {
        assert_eq!(cleaned(text), REPLACEMENT.to_string(), "{text:?}");
    }
    // What only chooses the form of an emoji goes without a mark.
    assert_eq!(cleaned("\u{26a0}\u{fe0f} careful"), "\u{26a0} careful");
    // Line breaks and tabs are what code is made of: they stay.
    assert_eq!(cleaned("fn a() {\n\tb();\n}\n"), "fn a() {\n\tb();\n}\n");
    // Two characters that mean one line break are one line break.
    assert_eq!(cleaned("one\r\ntwo\r\n"), "one\ntwo\n");
    // What can be read stays as it is, whatever it says.
    let plain = "gr\u{fc}n \u{2713} \u{65e5}\u{672c} `code` **bold**";
    assert_eq!(cleaned(plain), plain);
}

#[test]
fn what_the_user_typed_is_cut_to_a_few_lines() {
    assert_eq!(typed("fix the parser"), ("fix the parser".to_owned(), 0));
    // Blank lines around it do not count, a tab is four blanks.
    assert_eq!(
        typed("\n\n one\n\ttwo \n\n"),
        ("one\n    two".to_owned(), 0)
    );

    let pasted: String = (0..TYPED_LINES + 30)
        .map(|line| format!("line {line}\n"))
        .collect();
    let (shown, more) = typed(&pasted);
    assert_eq!(shown.lines().count(), TYPED_LINES);
    assert_eq!(more, 30);
    assert!(shown.starts_with("line 0\nline 1\n"));

    // One endless line is cut, and says so with a sign.
    let endless = "x".repeat(TYPED_COLUMNS + 500);
    let (shown, more) = typed(&endless);
    assert_eq!(shown.chars().count(), TYPED_COLUMNS + 1);
    assert!(shown.ends_with('\u{2026}'));
    assert_eq!(more, 0);

    // What does not show is not shown here either.
    let (shown, _) = typed("rm -rf \u{1b}[2K\u{202e}");
    assert!(!shown.chars().any(char::is_control), "{shown:?}");
    assert!(!shown.contains('\u{202e}'));
}

#[test]
fn each_state_has_a_mark_of_its_own_and_words_in_both_languages() {
    let states = [
        (PanelState::Working, "agent_panel.state_working"),
        (PanelState::Waiting, "agent_panel.state_waiting"),
        (PanelState::Done, "agent_panel.state_done"),
        (PanelState::Unknown, "agent_panel.state_unknown"),
    ];
    // The marks differ, so that a state is told without its colour.
    let mut marks: Vec<&str> = states.iter().map(|(state, _)| state_mark(*state)).collect();
    marks.sort_unstable();
    marks.dedup();
    assert_eq!(marks.len(), states.len());

    for locale in ["de", "en"] {
        let mut words: Vec<String> = states
            .iter()
            .map(|(_, key)| mimir_ui::text(key, locale))
            .collect();
        words.sort();
        words.dedup();
        assert_eq!(words.len(), states.len(), "{locale}: {words:?}");
    }
    // Who is waited for is said in so many words.
    assert_eq!(state_words(PanelState::Waiting), "waits for you");
    assert_eq!(
        mimir_ui::text("agent_panel.state_waiting", "de"),
        "wartet auf dich"
    );
}

#[test]
fn entries_that_could_not_be_read_are_said_as_a_number_in_a_sentence() {
    assert_eq!(skipped_text(0), None);
    let one = skipped_text(1).expect("one entry is said");
    let many = skipped_text(17).expect("many entries are said");
    assert!(one.contains('1'), "{one}");
    assert!(many.contains("17"), "{many}");
    assert_ne!(one, many.replace("17", "1"), "one entry has its own words");
}

#[test]
fn a_turn_says_its_day_where_the_day_is_another_one() {
    // 19 December 2026, 00:00:00 UTC, in milliseconds since the Unix epoch.
    const DAY: u64 = 1_797_638_400_000;
    let at = |hours: u64, minutes: u64, seconds: u64| {
        DAY + (hours * 3600 + minutes * 60 + seconds) * 1000
    };

    // The first turn that has a time says which day and which zone.
    assert_eq!(turn_time(at(14, 3, 7), None), "2026-12-19 14:03:07 UTC");
    // On the same day the time of day is enough.
    assert_eq!(turn_time(at(14, 3, 9), Some(at(14, 3, 7))), "14:03:09");
    // Past midnight the day stands there again.
    assert_eq!(
        turn_time(DAY + 86_400_000 + 1000, Some(at(23, 59, 59))),
        "2026-12-20 00:00:01 UTC"
    );
}

#[test]
fn every_text_of_the_panel_exists_in_german_and_english() {
    for key in [
        "agent_panel.title",
        "agent_panel.close",
        "agent_panel.state_working",
        "agent_panel.state_waiting",
        "agent_panel.state_done",
        "agent_panel.state_unknown",
        "agent_panel.no_agent",
        "agent_panel.no_turns",
        "agent_panel.skipped_one",
        "agent_panel.skipped_many",
        "agent_panel.you",
        "agent_panel.time_on_day",
        "agent_panel.typed_more_one",
        "agent_panel.typed_more_many",
        "agent_panel.text_cut",
        "agent_panel.code_copy",
        "agent_panel.code_copied",
        "agent_panel.answer_copied",
        "agent_panel.to_newest",
        "agent_panel.newer_arrived",
        "agent_panel.target_hint",
        "agent_panel.target_differs",
        "settings.scope_agent_panel",
        "keys.agent_panel_next",
        "keys.agent_panel_previous",
        "keys.agent_panel_choose",
        "keys.agent_panel_newest",
        "keys.agent_panel_page_up",
        "keys.agent_panel_page_down",
        "keys.agent_panel_copy_answer",
        "keys.agent_panel_close",
    ] {
        for locale in ["de", "en"] {
            let text = mimir_ui::text(key, locale);
            // A key without a text comes back as the key itself.
            assert_ne!(text, key, "{locale}");
            assert!(!text.is_empty(), "{locale}: {key}");
        }
    }
    // The action keeps its name when it has been used.
    assert_eq!(mimir_ui::text("agent_panel.code_copy", "en"), "Copy");
    assert_eq!(mimir_ui::text("agent_panel.code_copied", "en"), "Copied");
    assert_eq!(mimir_ui::text("agent_panel.code_copy", "de"), "Kopieren");
    assert_eq!(mimir_ui::text("agent_panel.code_copied", "de"), "Kopiert");
}

// The panel under simulated input.

#[gpui::test]
fn without_an_agent_the_panel_says_so_and_shows_nothing_else(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);

    assert!(shown(cx, "agent-panel"));
    assert!(shown(cx, "agent-panel-band"));
    assert!(shown(cx, "agent-panel-close"));
    assert!(shown(cx, "agent-panel-empty"));
    for part in [
        "agent-panel-state",
        "agent-panel-turns",
        "agent-panel-newer",
        "agent-panel-skipped",
    ] {
        assert!(!shown(cx, part), "{part}");
    }
    assert!(panel.read_with(cx, |panel, _| panel.content().is_none()));
    // The sentence says what would make the panel show something.
    let sentence = mimir_ui::text("agent_panel.no_agent", "en");
    assert!(sentence.contains("Claude Code"), "{sentence}");

    // With an agent the sentence is gone, and back again without it.
    show(&panel, cx, answer("An answer."));
    assert!(!shown(cx, "agent-panel-empty"));
    assert!(shown(cx, "agent-panel-turns"));
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.content().cloned()),
        Some(answer("An answer."))
    );

    panel.update(cx, |panel, cx| panel.set_content(None, cx));
    cx.run_until_parked();
    assert!(shown(cx, "agent-panel-empty"));
    assert!(!shown(cx, "agent-panel-turns"));
    assert!(!shown(cx, "agent-panel-state"));
}

#[gpui::test]
fn when_the_core_cannot_tell_what_runs_the_panel_says_so(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);

    // Not that no agent runs: that Mimir cannot tell.
    panel.update(cx, |panel, cx| panel.set_untold(true, cx));
    cx.run_until_parked();
    assert!(shown(cx, "agent-panel-untold"));
    assert!(!shown(cx, "agent-panel-empty"));
    assert!(!shown(cx, "agent-panel-state"));

    // An agent to show: the sentence is gone.
    show(&panel, cx, answer("An answer."));
    assert!(!shown(cx, "agent-panel-untold"));
    assert!(shown(cx, "agent-panel-turns"));

    // No agent, and the core could tell: the sentence for no agent.
    panel.update(cx, |panel, cx| {
        panel.set_untold(false, cx);
        panel.set_content(None, cx);
    });
    cx.run_until_parked();
    assert!(shown(cx, "agent-panel-empty"));
    assert!(!shown(cx, "agent-panel-untold"));

    for locale in ["de", "en"] {
        let text = mimir_ui::text("agent_panel.cannot_tell", locale);
        assert_ne!(text, "agent_panel.cannot_tell", "{locale}");
        assert_ne!(
            text,
            mimir_ui::text("agent_panel.no_agent", locale),
            "{locale}"
        );
    }
}

#[gpui::test]
fn the_band_says_which_agent_where_and_what_it_does(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, answer("An answer."));

    let band = bounds(cx, "agent-panel-band");
    let whole = bounds(cx, "agent-panel");
    for part in [
        "agent-panel-agent",
        "agent-panel-close",
        "agent-panel-state",
        "agent-panel-place",
    ] {
        let place = bounds(cx, part);
        assert!(inside(place, band), "{part}: {place:?} in {band:?}");
    }
    // The band is at the top of the panel and as wide; the turns start
    // under it, so it is never scrolled away.
    assert!(near(band.top(), whole.top()));
    assert!(near(band.right(), whole.right()));
    assert!(bounds(cx, "agent-panel-turns").top() >= band.bottom() - px(0.5));
    // The way out is the last thing in the first row.
    let close = bounds(cx, "agent-panel-close");
    assert!(bounds(cx, "agent-panel-agent").right() <= close.left());
    // What it does stands under which agent it is.
    assert!(bounds(cx, "agent-panel-state").top() >= close.bottom() - px(0.5));
}

#[gpui::test]
fn only_an_agent_that_waits_lights_the_lamp(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);

    for (state, waits) in [
        (PanelState::Working, false),
        (PanelState::Waiting, true),
        (PanelState::Done, false),
        (PanelState::Unknown, false),
    ] {
        show(
            &panel,
            cx,
            PanelContent {
                state,
                ..answer("An answer.")
            },
        );
        assert!(shown(cx, "agent-panel-state"), "{state:?}");
        // The lit tile, and behind it the surface of that lamp across the
        // panel: nobody overlooks it, and nothing else has a colour.
        assert_eq!(lit(cx, WAITING), usize::from(waits), "{state:?}");
        assert_eq!(lit(cx, WAITING_SURFACE), usize::from(waits), "{state:?}");
        assert_eq!(lit(cx, FAILED), 0, "{state:?}");
    }
}

#[gpui::test]
fn the_strip_of_a_waiting_agent_reaches_across_the_panel(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(
        &panel,
        cx,
        PanelContent {
            state: PanelState::Waiting,
            ..answer("Shall I run the migration?")
        },
    );

    let strip = bounds(cx, "agent-panel-strip");
    let whole = bounds(cx, "agent-panel");
    assert!(strip.size.width >= whole.size.width - px(2.), "{strip:?}");
    assert!(inside(bounds(cx, "agent-panel-state"), strip));
}

#[gpui::test]
fn a_session_without_turns_says_what_will_stand_there(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, session(Vec::new()));

    assert!(shown(cx, "agent-panel-no-turns"));
    assert!(shown(cx, "agent-panel-state"));
    assert!(!shown(cx, "agent-panel-empty"));
    assert!(!shown(cx, "agent-panel-turn-0"));
    assert!(!shown(cx, "agent-panel-newer"));

    show(&panel, cx, session(vec![user("Hello")]));
    assert!(!shown(cx, "agent-panel-no-turns"));
    assert!(shown(cx, "agent-panel-turn-0"));
}

#[gpui::test]
fn entries_that_could_not_be_read_are_counted_above_the_turns(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, answer("An answer."));
    assert!(!shown(cx, "agent-panel-skipped"), "nothing is said at zero");

    show(
        &panel,
        cx,
        PanelContent {
            skipped: 3,
            ..answer("An answer.")
        },
    );
    let said = bounds(cx, "agent-panel-skipped");
    let turns = bounds(cx, "agent-panel-turns");
    // It says how complete the list is, so it stands with the list, above
    // it, and does not scroll away with it.
    assert!(said.top() >= bounds(cx, "agent-panel-band").bottom() - px(0.5));
    assert!(said.bottom() <= turns.top() + px(0.5));
}

#[gpui::test]
fn the_newest_answer_is_in_view_when_content_arrives(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, long(40));

    let turns = bounds(cx, "agent-panel-turns");
    let newest = bounds(cx, "agent-panel-turn-79");
    assert!(
        near(newest.bottom(), turns.bottom()),
        "the newest turn ends at {:?}, the list at {:?}",
        newest.bottom(),
        turns.bottom()
    );
    assert!(
        !shown(cx, "agent-panel-turn-0"),
        "the oldest is out of view"
    );
    assert!(follows(&panel, cx));
    assert!(!shown(cx, "agent-panel-newer"));
}

#[gpui::test]
fn new_content_keeps_the_end_in_view_while_the_user_is_there(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, long(40));

    // A turn arrives, then the last turn gets longer.
    let mut content = long(40);
    content.turns.push(user("One more question"));
    show(&panel, cx, content.clone());
    let turns = bounds(cx, "agent-panel-turns");
    assert!(near(
        bounds(cx, "agent-panel-turn-80").bottom(),
        turns.bottom()
    ));

    content.turns.push(agent(vec![tool("Bash", "cargo test")]));
    show(&panel, cx, content.clone());
    assert!(near(
        bounds(cx, "agent-panel-turn-81").bottom(),
        turns.bottom()
    ));

    content.turns[81].parts.push(text(
        "The tests pass.\n\nHere is what I changed:\n\n- the parser\n- its tests\n",
    ));
    show(&panel, cx, content);
    assert!(near(
        bounds(cx, "agent-panel-turn-81").bottom(),
        turns.bottom()
    ));
    assert!(follows(&panel, cx));
    assert!(!shown(cx, "agent-panel-newer"));
}

#[gpui::test]
fn nothing_moves_under_a_user_who_scrolled_up_and_a_marker_leads_to_the_end(
    cx: &mut TestAppContext,
) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, long(40));

    wheel(cx, 150.);
    assert!(!follows(&panel, cx));
    // The marker is there as soon as the list does not show its end. It
    // does not say that something is new: nothing is.
    assert!(shown(cx, "agent-panel-newer"));
    assert!(!panel.read_with(cx, |panel, _| panel.has_newer()));

    let painted = painted_turns(cx, 80);
    let read = *painted.first().expect("some turn is in view");
    assert!(
        !painted.contains(&79),
        "the list was scrolled up: {painted:?}"
    );
    let before = bounds(cx, &format!("agent-panel-turn-{read}"));

    // More arrives: a new turn, and then that turn gets longer.
    let mut content = long(40);
    content.turns.push(says("Something new."));
    show(&panel, cx, content.clone());
    content.turns[80].parts.push(text("And more of it."));
    show(&panel, cx, content);

    assert_eq!(bounds(cx, &format!("agent-panel-turn-{read}")), before);
    assert!(!shown(cx, "agent-panel-turn-80"), "the new turn is below");
    assert!(panel.read_with(cx, |panel, _| panel.has_newer()));

    // The marker leads to the end, and the list stays there from then on.
    click(cx, "agent-panel-newer");
    let turns = bounds(cx, "agent-panel-turns");
    assert!(near(
        bounds(cx, "agent-panel-turn-80").bottom(),
        turns.bottom()
    ));
    assert!(follows(&panel, cx));
    assert!(!shown(cx, "agent-panel-newer"));
    assert!(!panel.read_with(cx, |panel, _| panel.has_newer()));
}

#[gpui::test]
fn the_end_key_goes_to_the_newest(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, long(40));
    wheel(cx, 300.);
    assert!(!shown(cx, "agent-panel-turn-79"));

    // Without the keyboard the key is not the panel's.
    cx.simulate_keystrokes("end");
    assert!(!shown(cx, "agent-panel-turn-79"));

    cx.focus(&panel);
    cx.simulate_keystrokes("end");

    let turns = bounds(cx, "agent-panel-turns");
    assert!(near(
        bounds(cx, "agent-panel-turn-79").bottom(),
        turns.bottom()
    ));
    assert!(follows(&panel, cx));
    assert!(!shown(cx, "agent-panel-newer"));
}

#[gpui::test]
fn a_list_scrolled_back_to_its_end_follows_again(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, long(40));
    wheel(cx, 120.);
    assert!(!follows(&panel, cx));

    wheel(cx, -10_000.);

    assert!(follows(&panel, cx));
    assert!(!shown(cx, "agent-panel-newer"));
    let mut content = long(40);
    content.turns.push(says("Something new."));
    show(&panel, cx, content);
    let turns = bounds(cx, "agent-panel-turns");
    assert!(near(
        bounds(cx, "agent-panel-turn-80").bottom(),
        turns.bottom()
    ));
}

#[gpui::test]
fn the_page_keys_read_on_without_a_pointer(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, long(40));
    cx.focus(&panel);

    cx.simulate_keystrokes("pageup");
    assert!(!follows(&panel, cx));
    assert!(!shown(cx, "agent-panel-turn-79"));
    assert!(shown(cx, "agent-panel-newer"));

    cx.simulate_keystrokes("home");
    assert!(shown(cx, "agent-panel-turn-0"));
    let turns = bounds(cx, "agent-panel-turns");
    assert!(near(bounds(cx, "agent-panel-turn-0").top(), turns.top()));

    cx.simulate_keystrokes("end");
    assert!(shown(cx, "agent-panel-turn-79"));
    assert!(follows(&panel, cx));
}

#[gpui::test]
fn content_of_another_session_starts_at_its_end(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, long(40));
    wheel(cx, 300.);
    assert!(!follows(&panel, cx));

    // Another first turn: this is not the session that was shown.
    let mut other = long(30);
    other.turns[0] = user("Another question altogether");
    show(&panel, cx, other);

    assert!(follows(&panel, cx));
    assert!(!shown(cx, "agent-panel-newer"));
    let turns = bounds(cx, "agent-panel-turns");
    assert!(near(
        bounds(cx, "agent-panel-turn-59").bottom(),
        turns.bottom()
    ));

    // And so is the same conversation in another place.
    wheel(cx, 300.);
    assert!(!follows(&panel, cx));
    let mut moved = long(30);
    moved.turns[0] = user("Another question altogether");
    moved.place = "other-host ~/src/project".to_owned();
    show(&panel, cx, moved);
    assert!(follows(&panel, cx));
}

#[gpui::test]
fn two_thousand_turns_build_only_what_is_seen(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, long(1000));

    assert!(shown(cx, "agent-panel-turn-1999"), "the newest is in view");
    assert!(!shown(cx, "agent-panel-turn-0"));
    assert!(!shown(cx, "agent-panel-turn-1000"));
    // What is in view and a little around it, not the session.
    let built = panel.read_with(cx, |panel, _| panel.turns_built());
    assert!((1..200).contains(&built), "{built} turns were built");

    // The numbers of links count through the whole session all the same.
    let mut content = long(1000);
    content.turns[3] = says("See <https://example.org/early>.");
    content.turns.push(says("See <https://example.org/late>."));
    show(&panel, cx, content);
    assert_eq!(
        links(&panel, cx),
        ["https://example.org/early", "https://example.org/late"]
    );
    assert!(shown(cx, "agent-panel-link-1"));
    assert!(!shown(cx, "agent-panel-link-0"));
    let built = panel.read_with(cx, |panel, _| panel.turns_built());
    assert!((1..200).contains(&built), "{built} turns were built");
}

#[gpui::test]
fn a_click_on_a_link_tells_the_owner_its_target_and_does_nothing_else(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    cx.write_to_clipboard(ClipboardItem::new_string("kept".into()));
    show(
        &panel,
        cx,
        answer("See [the docs](https://example.org/vte) for more."),
    );
    assert_eq!(links(&panel, cx), [DOCS]);

    click(cx, "agent-panel-link-0");

    assert_eq!(
        *events.borrow(),
        [AgentPanelEvent::LinkChosen(DOCS.to_owned())]
    );
    assert_eq!(clipboard(cx).as_deref(), Some("kept"));

    // Beside the link a click tells nothing.
    events.borrow_mut().clear();
    let view = view_of(&panel, cx, 1, 0);
    for word in ["See", "more"] {
        let position = middle_of(&view, cx, 0, word);
        cx.simulate_click(position, Modifiers::none());
    }
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn a_link_shows_where_it_really_leads_before_it_is_opened(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    // The words of the second link name one address, the link another.
    show(
        &panel,
        cx,
        answer(
            "See [the docs](https://example.org/vte).\n\n\
             Then open [https://example.org/safe](https://example.net/other).",
        ),
    );
    assert_eq!(links(&panel, cx), [DOCS, "https://example.net/other"]);
    assert_eq!(target(&panel, cx), None);
    assert!(!shown(cx, "agent-panel-target"));
    assert!(shown(cx, "agent-panel-hint"));
    let foot = bounds(cx, "agent-panel-foot");
    let first_turn = bounds(cx, "agent-panel-turn-0");

    point_at(cx, "agent-panel-link-0");
    assert_eq!(target(&panel, cx).as_deref(), Some(DOCS));
    assert!(shown(cx, "agent-panel-target"));
    assert!(!shown(cx, "agent-panel-target-differs"));
    assert!(inside(
        bounds(cx, "agent-panel-target"),
        bounds(cx, "agent-panel")
    ));
    // The line is fixed: showing an address moves nothing in the list.
    assert_eq!(bounds(cx, "agent-panel-turn-0"), first_turn);
    assert!(near(bounds(cx, "agent-panel-foot").bottom(), foot.bottom()));

    // The address, not the words, and the panel says that they differ.
    point_at(cx, "agent-panel-link-1");
    assert_eq!(
        target(&panel, cx).as_deref(),
        Some("https://example.net/other")
    );
    assert!(shown(cx, "agent-panel-target-differs"));
    assert!(panel.read_with(cx, |panel, _| panel.target_differs()));

    // Nothing was opened by pointing.
    assert!(events.borrow().is_empty());
    click(cx, "agent-panel-link-1");
    assert_eq!(
        *events.borrow(),
        [AgentPanelEvent::LinkChosen(
            "https://example.net/other".to_owned()
        )]
    );

    // Off the links the line shows no address any more.
    point_at(cx, "agent-panel-band");
    assert_eq!(target(&panel, cx), None);
    assert!(!shown(cx, "agent-panel-target"));
}

#[gpui::test]
fn enter_chooses_the_link_with_the_keyboard_once_its_target_is_shown(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        answer("See [the docs](https://example.org/vte) and https://ci.example.org/run/7 too."),
    );
    assert_eq!(links(&panel, cx), [DOCS, RUN]);
    cx.focus(&panel);
    assert_eq!(target(&panel, cx), None);

    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "agent-panel-link-0"));
    assert!(!outlined(cx, "agent-panel-link-1"));
    assert_eq!(target(&panel, cx).as_deref(), Some(DOCS));
    assert!(shown(cx, "agent-panel-target"));
    assert!(
        events.borrow().is_empty(),
        "the keyboard on a link opens nothing"
    );

    cx.simulate_keystrokes("enter");
    assert_eq!(
        *events.borrow(),
        [AgentPanelEvent::LinkChosen(DOCS.to_owned())]
    );

    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "agent-panel-link-1"));
    assert_eq!(target(&panel, cx).as_deref(), Some(RUN));
    cx.simulate_keystrokes("space");
    assert_eq!(
        *events.borrow(),
        [
            AgentPanelEvent::LinkChosen(DOCS.to_owned()),
            AgentPanelEvent::LinkChosen(RUN.to_owned())
        ]
    );
}

#[gpui::test]
fn the_keyboard_opens_only_what_the_fixed_line_shows(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        answer("See [the docs](https://example.org/vte) and https://ci.example.org/run/7 too."),
    );
    cx.focus(&panel);
    cx.simulate_keystrokes("tab");
    assert_eq!(target(&panel, cx).as_deref(), Some(DOCS));

    // The pointer comes onto the other link: the line shows that one.
    point_at(cx, "agent-panel-link-1");
    assert_eq!(target(&panel, cx).as_deref(), Some(RUN));

    // Enter does not open a link whose address is not the one shown. It
    // shows the address of the link with the keyboard and opens nothing.
    cx.simulate_keystrokes("enter");
    assert!(events.borrow().is_empty());
    assert_eq!(target(&panel, cx).as_deref(), Some(DOCS));

    cx.simulate_keystrokes("enter");
    assert_eq!(
        *events.borrow(),
        [AgentPanelEvent::LinkChosen(DOCS.to_owned())]
    );
}

#[gpui::test]
fn a_target_that_is_not_on_the_web_cannot_be_chosen(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        answer(
            "Now [run](javascript:alert(1)) it, [open](file:///etc/passwd) it, \
             [connect](ssh://host.example/) or go to \
             [https://example.org/safe](javascript:alert(2)).",
        ),
    );

    // None of them is a link: not for the pointer,
    assert!(links(&panel, cx).is_empty());
    assert!(!shown(cx, "agent-panel-link-0"));
    let view = view_of(&panel, cx, 1, 0);
    // (Of the last link a word in its middle: the line breaks inside the
    // address, and a place at the break is the end of one line and the
    // start of the next.)
    for word in ["run", "open", "connect", "safe"] {
        let position = middle_of(&view, cx, 0, word);
        cx.simulate_mouse_move(position, None::<MouseButton>, Modifiers::none());
        assert_eq!(target(&panel, cx), None, "{word}");
        cx.simulate_click(position, Modifiers::none());
    }
    assert!(events.borrow().is_empty());

    // and not for the keyboard, which finds nothing to stop at.
    cx.focus(&panel);
    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "agent-panel-close"));
    assert_eq!(target(&panel, cx), None);
    cx.simulate_keystrokes("shift-tab");
    assert!(outlined(cx, "agent-panel-close"));
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn a_bare_address_is_a_link_to_itself(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        answer("The run is at https://ci.example.org/run/7."),
    );
    // Without the full stop of the sentence.
    assert_eq!(links(&panel, cx), [RUN]);

    point_at(cx, "agent-panel-link-0");
    assert_eq!(target(&panel, cx).as_deref(), Some(RUN));
    assert!(!panel.read_with(cx, |panel, _| panel.target_differs()));
    click(cx, "agent-panel-link-0");

    assert_eq!(
        *events.borrow(),
        [AgentPanelEvent::LinkChosen(RUN.to_owned())]
    );
}

#[gpui::test]
fn a_drag_that_starts_on_a_link_selects_and_opens_nothing(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        answer("See [the docs](https://example.org/vte) for more."),
    );
    let view = view_of(&panel, cx, 1, 0);
    // "See the docs for more.": from the "d" of "docs" to behind "for".
    let from = middle_of(&view, cx, 0, "docs");
    let to = left_edge(&view, cx, 0, 16);

    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());

    assert!(events.borrow().is_empty());
    let copied = clipboard(cx).expect("the drag selected text");
    assert!(copied.ends_with("ocs for"), "{copied:?}");
}

/// The answers of the tests that copy code: what the agent wrote, and what
/// its code block holds.
fn code_cases() -> Vec<(&'static str, String, String)> {
    let long_line = format!("echo {}", "x".repeat(5000));
    vec![
        (
            "plain",
            "```rust\nfn main() {}\n```\n".to_owned(),
            "fn main() {}".to_owned(),
        ),
        (
            "a line break at its end",
            "```sh\ncargo test\n\n```\n".to_owned(),
            "cargo test\n".to_owned(),
        ),
        (
            "blank lines inside and blanks at the end of a line",
            "```\none  \n\n\nfour\n```\n".to_owned(),
            "one  \n\n\nfour".to_owned(),
        ),
        (
            "tabs",
            "```make\nall:\n\tcc -o a a.c\n\t\techo done\n```\n".to_owned(),
            "all:\n\tcc -o a a.c\n\t\techo done".to_owned(),
        ),
        (
            "a very long line",
            format!("```sh\n{long_line}\n```\n"),
            long_line,
        ),
        (
            "backticks inside",
            "````md\n```rust\nlet x = `y`;\n```\n````\n".to_owned(),
            "```rust\nlet x = `y`;\n```".to_owned(),
        ),
    ]
}

#[gpui::test]
fn the_copy_action_puts_exactly_the_code_on_the_clipboard(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);

    for (case, markdown, code) in code_cases() {
        cx.write_to_clipboard(ClipboardItem::new_string("something else".into()));
        show(
            &panel,
            cx,
            session(vec![
                user(case),
                says(&format!("Run this:\n\n{markdown}\nThat is all.")),
            ]),
        );
        assert!(shown(cx, "agent-panel-code-0"), "{case}");
        assert!(!shown(cx, "agent-panel-copy-1"), "{case}");

        click(cx, "agent-panel-copy-0");

        // Byte for byte: no frame, no line number, no line break added.
        assert_eq!(
            clipboard(cx).map(String::into_bytes),
            Some(code.into_bytes()),
            "{case}"
        );
    }
}

#[gpui::test]
fn each_code_block_has_its_own_copy_action(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(
        &panel,
        cx,
        session(vec![
            says("First:\n\n```sh\nmake\n```\n"),
            user("And then?"),
            says("Then:\n\n```sh\nmake test\n```\n\nor\n\n```sh\nmake check\n```\n"),
        ]),
    );

    // They count through the session in the order they are read.
    for (number, code) in ["make", "make test", "make check"].into_iter().enumerate() {
        click(cx, &format!("agent-panel-copy-{number}"));
        assert_eq!(clipboard(cx).as_deref(), Some(code));
        let code = bounds(cx, &format!("agent-panel-code-{number}"));
        let action = bounds(cx, &format!("agent-panel-copy-{number}"));
        assert!(
            action.bottom() <= code.top() + px(0.5),
            "the action is above"
        );
    }
    assert!(!shown(cx, "agent-panel-copy-3"));
}

#[gpui::test]
fn the_copy_action_says_copied_for_a_moment_and_starts_no_selection(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        answer("First:\n\n```sh\nmake\n```\n\nThen:\n\n```sh\nmake test\n```\n"),
    );
    let copied =
        |cx: &mut VisualTestContext| panel.read_with(cx, |panel, cx| panel.copied_code(cx));
    assert_eq!(copied(cx), None);

    click(cx, "agent-panel-copy-1");
    assert_eq!(copied(cx), Some(1));
    // Nothing was selected, and nothing went to the primary selection.
    let view = view_of(&panel, cx, 1, 0);
    assert!(view.read_with(cx, |view, _| view.selection().is_none()));
    let primary = cx.update(|_, cx| cx.read_from_primary());
    assert_eq!(primary.and_then(|item| item.text()), None);

    cx.executor().advance_clock(COPIED_FOR / 2);
    cx.run_until_parked();
    assert_eq!(copied(cx), Some(1));
    cx.executor().advance_clock(COPIED_FOR);
    cx.run_until_parked();
    assert_eq!(copied(cx), None);
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn a_long_line_of_code_does_not_widen_the_panel(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    let long_line = format!("echo {}", "x".repeat(5000));
    show(
        &panel,
        cx,
        answer(&format!("Run:\n\n```sh\n{long_line}\n```\n")),
    );

    let whole = bounds(cx, "agent-panel");
    assert!(near(whole.size.width, px(PANEL)), "{whole:?}");
    for part in [
        "agent-panel-turn-1",
        "agent-panel-code-0",
        "agent-panel-copy-0",
        "agent-panel-band",
    ] {
        let place = bounds(cx, part);
        assert!(
            place.left() >= whole.left() - px(0.5) && place.right() <= whole.right() + px(0.5),
            "{part}: {place:?} in {whole:?}"
        );
    }
    // The code is one line high, not wrapped into many.
    let code = bounds(cx, "agent-panel-code-0");
    assert!(code.size.height < px(3. * TEXT_LINE), "{code:?}");
    assert_nothing_beside_the_panel(cx);
}

#[gpui::test]
fn a_tool_call_is_one_line_whatever_it_was_called_on(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    let endless = "cargo test --workspace ".repeat(200);
    show(
        &panel,
        cx,
        session(vec![agent(vec![
            tool("Read", "src/parser.rs"),
            tool("Bash", &endless),
            tool("Bash", "printf 'a\nb\nc'\n\n\necho done"),
            tool(&"VeryLongToolName".repeat(40), "x"),
            text("Done."),
        ])]),
    );

    let turn = bounds(cx, "agent-panel-turn-0");
    let mut lines = Vec::new();
    for number in 0..4 {
        let line = bounds(cx, &format!("agent-panel-tool-{number}"));
        assert_eq!(line.size.height, px(TEXT_LINE), "tool call {number}");
        assert!(inside(line, turn), "tool call {number}: {line:?}");
        lines.push(line);
    }
    assert!(!shown(cx, "agent-panel-tool-4"));
    // One under the other, in the order the agent called them.
    for pair in lines.windows(2) {
        assert!(pair[1].top() >= pair[0].bottom() - px(0.5), "{pair:?}");
    }
    assert_nothing_beside_the_panel(cx);
}

#[gpui::test]
fn what_the_user_typed_stands_behind_a_prompt_sign(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(
        &panel,
        cx,
        session(vec![
            user("fix the parser, it loses the last byte"),
            says("The bug is in `advance`."),
        ]),
    );

    // The shape tells the two apart, not a colour: what was typed has the
    // sign of a prompt before it and stands further in.
    let sign = bounds(cx, "agent-panel-prompt-0");
    let typed = bounds(cx, "agent-panel-typed-0");
    let turn = bounds(cx, "agent-panel-turn-0");
    assert!(inside(sign, turn) && inside(typed, turn));
    assert!(
        sign.right() <= typed.left() + px(0.5),
        "{sign:?}, {typed:?}"
    );
    assert!(near(sign.top(), typed.top()));
    assert!(!shown(cx, "agent-panel-prompt-1"));
    assert!(!shown(cx, "agent-panel-typed-1"));
    // The answer starts at the edge the sign stands at.
    let answer = view_of(&panel, cx, 1, 0);
    let said = left_edge(&answer, cx, 0, 0);
    assert!(near(said.x, sign.left()), "{said:?}, {sign:?}");
    assert!(typed.left() > said.x);
}

#[gpui::test]
fn characters_that_do_not_show_are_neither_shown_nor_copied(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        session(vec![
            user("ok\u{1b}[2J"),
            agent(vec![
                tool("Bash\u{7}", "echo \u{1b}[31mred\nrm -rf \u{202e}x"),
                text(
                    "Fine\u{1b}[0m.\u{200b} See https://example.org/\u{202e}evil too.\n\n\
                     ```sh\necho \u{1b}]0;title\u{7}\n```\n",
                ),
            ]),
        ]),
    );

    // The text the panel shows and copies holds none of them.
    let hidden = |text: &str| {
        text.chars()
            .any(|character| character.is_control() && character != '\n')
            || text.contains(['\u{200b}', '\u{202e}'])
    };
    let said = panel
        .read_with(cx, |panel, _| panel.last_answer())
        .expect("the agent said something");
    assert!(!hidden(&said), "{said:?}");
    assert!(said.contains(REPLACEMENT));
    let view = view_of(&panel, cx, 1, 1);
    view.read_with(cx, |view, _| {
        for block in view.document().blocks() {
            assert!(!hidden(&block.text), "{:?}", block.text);
        }
    });

    // The copy of the code is what was seen, not what was hidden in it.
    click(cx, "agent-panel-copy-0");
    let copied = clipboard(cx).expect("the code was copied");
    assert_eq!(copied, format!("echo {REPLACEMENT}]0;title{REPLACEMENT}"));

    // An address ends where such a character stood.
    assert_eq!(links(&panel, cx), ["https://example.org/"]);
    // The tool call is still one line.
    let line = bounds(cx, "agent-panel-tool-0");
    assert_eq!(line.size.height, px(TEXT_LINE));
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn text_is_selected_across_paragraphs_and_copied_with_the_usual_key(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(
        &panel,
        cx,
        answer("The **bold** truth.\n\nSecond paragraph.\n\n```sh\nmake\n```\n"),
    );
    let view = view_of(&panel, cx, 1, 0);
    let from = left_edge(&view, cx, 0, 4);
    let to = left_edge(&view, cx, 1, 6);

    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());

    // Selecting copies at once, without the marks of the formatting.
    assert_eq!(clipboard(cx).as_deref(), Some("bold truth.\n\nSecond"));

    // The press gave the panel the keyboard: the usual keys copy again.
    for keystroke in ["ctrl-shift-c", "ctrl-c"] {
        cx.write_to_clipboard(ClipboardItem::new_string("something else".into()));
        cx.simulate_keystrokes(keystroke);
        assert_eq!(
            clipboard(cx).as_deref(),
            Some("bold truth.\n\nSecond"),
            "{keystroke}"
        );
    }

    // News about something else leaves the selection where it is.
    show(
        &panel,
        cx,
        PanelContent {
            state: PanelState::Waiting,
            ..answer("The **bold** truth.\n\nSecond paragraph.\n\n```sh\nmake\n```\n")
        },
    );
    assert!(view_of(&panel, cx, 1, 0) == view, "the text is the same");
    assert_eq!(
        view.read_with(cx, |view, _| view.selected_text())
            .as_deref(),
        Some("bold truth.\n\nSecond")
    );
}

#[gpui::test]
fn a_turn_that_gets_longer_keeps_what_it_had(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    let mut content = session(vec![
        user("Fix it"),
        agent(vec![text("I will look at the parser first.")]),
    ]);
    show(&panel, cx, content.clone());
    let view = view_of(&panel, cx, 1, 0);
    let from = left_edge(&view, cx, 0, 2);
    let to = left_edge(&view, cx, 0, 11);
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    assert_eq!(clipboard(cx).as_deref(), Some("will look"));

    // The agent goes on in the same turn.
    content.turns[1].parts.push(tool("Read", "src/parser.rs"));
    content.turns[1].parts.push(text("Found it."));
    show(&panel, cx, content);

    assert!(
        view_of(&panel, cx, 1, 0) == view,
        "the first text is the same"
    );
    assert_eq!(
        view.read_with(cx, |view, _| view.selected_text())
            .as_deref(),
        Some("will look")
    );
    assert!(shown(cx, "agent-panel-tool-0"));
    assert!(panel.read_with(cx, |panel, _| panel.answer_view(1, 2).is_some()));
}

#[gpui::test]
fn a_press_into_another_text_takes_the_selection_back(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(
        &panel,
        cx,
        session(vec![
            says("The first answer."),
            user("And?"),
            says("The second answer."),
        ]),
    );
    let first = view_of(&panel, cx, 0, 0);
    let second = view_of(&panel, cx, 2, 0);
    let from = left_edge(&first, cx, 0, 4);
    let to = left_edge(&first, cx, 0, 9);
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    assert_eq!(
        first
            .read_with(cx, |view, _| view.selected_text())
            .as_deref(),
        Some("first")
    );

    let from = left_edge(&second, cx, 0, 4);
    let to = left_edge(&second, cx, 0, 10);
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());

    // One selection in the panel, and the key copies that one.
    assert!(first.read_with(cx, |view, _| view.selection().is_none()));
    cx.write_to_clipboard(ClipboardItem::new_string("something else".into()));
    cx.simulate_keystrokes("ctrl-shift-c");
    assert_eq!(clipboard(cx).as_deref(), Some("second"));
}

#[gpui::test]
fn one_key_copies_the_last_answer_of_the_agent_as_text(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(
        &panel,
        cx,
        session(vec![
            user("Fix it"),
            says("An older answer."),
            user("And the tests?"),
            agent(vec![
                text("First the **plan**."),
                tool("Bash", "make test"),
                text("Then run:\n\n```sh\nmake test\n```\n"),
            ]),
            user("Thanks"),
        ]),
    );
    let said = "First the plan.\n\nThen run:\n\nmake test";
    assert_eq!(
        panel
            .read_with(cx, |panel, _| panel.last_answer())
            .as_deref(),
        Some(said)
    );

    // Not without the keyboard.
    cx.write_to_clipboard(ClipboardItem::new_string("something else".into()));
    cx.simulate_keystrokes("ctrl-shift-a");
    assert_eq!(clipboard(cx).as_deref(), Some("something else"));

    cx.focus(&panel);
    cx.simulate_keystrokes("ctrl-shift-a");
    assert_eq!(clipboard(cx).as_deref(), Some(said));
    // The panel says so for a moment, in its fixed line.
    assert!(panel.read_with(cx, |panel, _| panel.says_copied()));
    assert!(shown(cx, "agent-panel-said"));
    cx.executor().advance_clock(SAID_FOR / 2);
    cx.run_until_parked();
    assert!(shown(cx, "agent-panel-said"));
    cx.executor().advance_clock(SAID_FOR);
    cx.run_until_parked();
    assert!(!panel.read_with(cx, |panel, _| panel.says_copied()));
    assert!(!shown(cx, "agent-panel-said"));

    // Where the agent has said nothing, the key copies nothing.
    show(&panel, cx, session(vec![user("Hello")]));
    cx.write_to_clipboard(ClipboardItem::new_string("something else".into()));
    cx.simulate_keystrokes("ctrl-shift-a");
    assert_eq!(clipboard(cx).as_deref(), Some("something else"));
    assert!(!panel.read_with(cx, |panel, _| panel.says_copied()));
}

#[gpui::test]
fn tab_walks_links_and_copy_actions_in_the_order_they_are_read(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        session(vec![
            user("Where is it? See https://example.org/typed"),
            agent(vec![
                tool("Read", "https://example.org/tool"),
                text(
                    "See [the docs](https://example.org/vte).\n\n\
                     ```sh\nmake\n```\n\n\
                     The run: https://ci.example.org/run/7\n",
                ),
            ]),
            says("And <https://example.org/last>."),
        ]),
    );
    // What the user typed and what a tool was called on are no links.
    assert_eq!(links(&panel, cx), [DOCS, RUN, "https://example.org/last"]);
    let stops = [
        "agent-panel-close",
        "agent-panel-link-0",
        "agent-panel-copy-0",
        "agent-panel-link-1",
        "agent-panel-link-2",
    ];
    let on = |cx: &mut VisualTestContext| -> Vec<&'static str> {
        stops
            .into_iter()
            .filter(|stop| outlined(cx, stop))
            .collect()
    };
    assert!(on(cx).is_empty(), "nothing has the keyboard yet");

    cx.focus(&panel);
    assert_eq!(on(cx), ["agent-panel-close"]);
    for stop in &stops[1..] {
        cx.simulate_keystrokes("tab");
        assert_eq!(on(cx), [*stop]);
    }
    // Behind the last one the keyboard is back in the band.
    cx.simulate_keystrokes("tab");
    assert_eq!(on(cx), ["agent-panel-close"]);

    // And back with Shift.
    for stop in stops[1..].iter().rev() {
        cx.simulate_keystrokes("shift-tab");
        assert_eq!(on(cx), [*stop]);
    }
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(on(cx), ["agent-panel-close"]);
    assert!(events.borrow().is_empty(), "walking opens nothing");

    // Enter on a copy action copies its code.
    cx.simulate_keystrokes("tab tab enter");
    assert_eq!(on(cx), ["agent-panel-copy-0"]);
    assert_eq!(clipboard(cx).as_deref(), Some("make"));
    assert_eq!(target(&panel, cx), None);
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn tab_starts_with_what_is_in_view_and_brings_what_it_reaches_into_view(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    let mut content = long(40);
    content.turns[1] = says("An early link: <https://example.org/early>.");
    content.turns[79] = says("A late link: <https://example.org/late>.");
    show(&panel, cx, content);
    assert!(shown(cx, "agent-panel-link-1"));
    assert!(!shown(cx, "agent-panel-link-0"));
    cx.focus(&panel);

    // The newest answer is in view: its link is the first stop, and the
    // list stays at its end.
    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "agent-panel-link-1"));
    assert_eq!(
        target(&panel, cx).as_deref(),
        Some("https://example.org/late")
    );
    assert!(follows(&panel, cx));
    assert!(!shown(cx, "agent-panel-newer"));

    // The one before it is far up: the list goes there.
    cx.simulate_keystrokes("shift-tab");
    assert!(outlined(cx, "agent-panel-link-0"));
    assert_eq!(
        target(&panel, cx).as_deref(),
        Some("https://example.org/early")
    );
    let turns = bounds(cx, "agent-panel-turns");
    let link = bounds(cx, "agent-panel-link-0");
    assert!(link.top() >= turns.top() - px(0.5) && link.bottom() <= turns.bottom() + px(0.5));
    assert!(!follows(&panel, cx));
}

#[gpui::test]
fn the_keyboard_arrives_on_the_way_out_and_on_nothing_that_opens(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        answer("See [the docs](https://example.org/vte)."),
    );
    cx.focus(&panel);
    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "agent-panel-link-0"));

    // The keyboard leaves and comes back: it is not on the link any more.
    cx.update(|window, cx| window.blur(cx));
    assert!(!outlined(cx, "agent-panel-link-0"));
    assert_eq!(target(&panel, cx), None);
    cx.focus(&panel);
    assert!(outlined(cx, "agent-panel-close"));
    assert!(!outlined(cx, "agent-panel-link-0"));

    // A stray Enter closes the panel and opens nothing.
    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), [AgentPanelEvent::Closed]);
}

#[gpui::test]
fn new_content_takes_the_keyboard_off_a_link_that_changed(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        answer("See [the docs](https://example.org/vte)."),
    );
    cx.focus(&panel);
    cx.simulate_keystrokes("tab");
    assert_eq!(target(&panel, cx).as_deref(), Some(DOCS));

    // The same words now lead elsewhere. Enter must not open that.
    show(
        &panel,
        cx,
        answer("See [the docs](https://example.net/other)."),
    );
    assert_eq!(target(&panel, cx), None);
    assert!(outlined(cx, "agent-panel-close"));
    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), [AgentPanelEvent::Closed]);
}

#[gpui::test]
fn escape_asks_the_owner_to_close_the_panel(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        answer("See [the docs](https://example.org/vte)."),
    );

    // Without the keyboard Escape is not the panel's.
    cx.simulate_keystrokes("escape");
    assert!(events.borrow().is_empty());

    cx.focus(&panel);
    cx.simulate_keystrokes("escape");
    assert_eq!(*events.borrow(), [AgentPanelEvent::Closed]);

    // From a link as well, and a press into the text gives the keyboard.
    events.borrow_mut().clear();
    cx.update(|window, cx| window.blur(cx));
    let view = view_of(&panel, cx, 1, 0);
    let position = middle_of(&view, cx, 0, "See");
    cx.simulate_click(position, Modifiers::none());
    cx.simulate_keystrokes("tab escape");
    assert_eq!(*events.borrow(), [AgentPanelEvent::Closed]);
}

#[gpui::test]
fn the_close_action_asks_the_owner_once_and_does_nothing_else(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);

    // Without an agent the way out is there all the same.
    click(cx, "agent-panel-close");
    assert_eq!(*events.borrow(), [AgentPanelEvent::Closed]);

    show(&panel, cx, answer("An answer."));
    click(cx, "agent-panel-close");
    assert_eq!(
        *events.borrow(),
        [AgentPanelEvent::Closed, AgentPanelEvent::Closed]
    );
    // The panel shows what it showed: closing is the owner's to do.
    assert!(shown(cx, "agent-panel-turn-1"));
}

#[gpui::test]
fn nothing_paints_outside_the_panel_at_320_and_at_900_pixels(cx: &mut TestAppContext) {
    let (host, panel, cx, _events) = open_in_host(cx);
    let long_line = format!("echo {}", "x".repeat(5000));
    let content = PanelContent {
        agent: "Claude Code with a name that goes on and on".to_owned(),
        place: "a-host-with-a-long-name.example ~/src/a/directory/far/down/in/the/tree".to_owned(),
        state: PanelState::Waiting,
        skipped: 12,
        turns: vec![
            PanelTurn {
                time_ms: Some(1_797_638_400_000),
                ..user(&"a prompt without an end ".repeat(60))
            },
            PanelTurn {
                time_ms: Some(1_797_638_460_000),
                ..agent(vec![
                    tool("Bash", &"cargo test --workspace ".repeat(100)),
                    text(&format!(
                        "# A heading that is long enough to need more than one line here\n\n\
                         See [the docs](https://example.org/vte) and \
                         https://example.org/{}.\n\n\
                         ```sh\n{long_line}\n```\n\n\
                         | a | b |\n|---|---|\n| {} | 2 |\n\n\
                         > a quote\n\n- [x] done\n",
                        "a".repeat(300),
                        "wide ".repeat(80),
                    )),
                ])
            },
        ],
    };

    for width in [320., 900.] {
        host.update(cx, |host, cx| {
            host.width = width;
            cx.notify();
        });
        show(&panel, cx, content.clone());
        let whole = bounds(cx, "agent-panel");
        assert!(near(whole.size.width, px(width)), "{whole:?}");
        assert!(near(whole.right(), px(WINDOW)), "{whole:?}");
        assert_nothing_beside_the_panel(cx);

        // Nor with the keyboard on a link, whose address is long, and
        // with the list scrolled up and its marker shown.
        cx.focus(&panel);
        cx.simulate_keystrokes("tab tab");
        assert!(shown(cx, "agent-panel-target"));
        assert_nothing_beside_the_panel(cx);
        cx.simulate_keystrokes("home");
        assert_nothing_beside_the_panel(cx);
        for part in [
            "agent-panel-band",
            "agent-panel-state",
            "agent-panel-place",
            "agent-panel-close",
            "agent-panel-skipped",
            "agent-panel-turns",
            "agent-panel-foot",
        ] {
            let place = bounds(cx, part);
            assert!(
                inside(place, whole),
                "{width}: {part} is {place:?} in {whole:?}"
            );
        }
        cx.simulate_keystrokes("end");
        cx.update(|window, cx| window.blur(cx));
    }
}

#[gpui::test]
fn the_keys_of_the_panel_do_nothing_while_it_has_no_keyboard(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    cx.write_to_clipboard(ClipboardItem::new_string("kept".into()));
    show(
        &panel,
        cx,
        answer("See [the docs](https://example.org/vte).\n\n```sh\nmake\n```\n"),
    );

    cx.simulate_keystrokes("tab enter space escape end home pageup ctrl-shift-a ctrl-c");

    assert!(events.borrow().is_empty());
    assert_eq!(clipboard(cx).as_deref(), Some("kept"));
    assert_eq!(target(&panel, cx), None);
    for stop in [
        "agent-panel-close",
        "agent-panel-link-0",
        "agent-panel-copy-0",
    ] {
        assert!(!outlined(cx, stop), "{stop}");
    }
}

// Merge requests and issues named by their number (docs/SPEC.md, "MR- und
// Issue-Verweise"): links like any other, to the address made from the
// remote of the pane the panel shows.

const GITLAB: &str = "https://gitlab.example.org/group/project";
const GITHUB: &str = "https://github.com/owner/repo";
const GITLAB_MR: &str = "https://gitlab.example.org/group/project/-/merge_requests/243";
const GITLAB_ISSUE: &str = "https://gitlab.example.org/group/project/-/issues/17";

/// The links of an answer with a remote, as (block, shown words, where it
/// leads).
fn links_with(markdown: &str, remote: Option<&str>) -> Vec<(usize, String, String)> {
    let document = Document::parse(markdown);
    answer_links_with_remote(&document, remote)
        .into_iter()
        .map(|link| {
            let words = &document.blocks()[link.block].text;
            (link.block, words[link.range].to_owned(), link.url)
        })
        .collect()
}

#[test]
fn a_reference_leads_to_the_address_its_forge_has_for_it() {
    let merge_request = Reference {
        sign: ReferenceSign::Bang,
        number: 243,
    };
    let issue = Reference {
        sign: ReferenceSign::Hash,
        number: 17,
    };
    assert_eq!(
        reference_address(GITLAB, merge_request).as_deref(),
        Some(GITLAB_MR)
    );
    assert_eq!(
        reference_address(GITLAB, issue).as_deref(),
        Some(GITLAB_ISSUE)
    );
    assert_eq!(
        reference_address(GITHUB, issue).as_deref(),
        Some("https://github.com/owner/repo/issues/17")
    );
    // GitHub has no merge requests, and an unknown forge has no addresses.
    assert_eq!(reference_address(GITHUB, merge_request), None);
    assert_eq!(
        reference_address("https://git.example.org/group/project", issue),
        None
    );
    assert_eq!(reference_address("not a remote", issue), None);
}

#[test]
fn with_a_remote_the_references_of_an_answer_are_links_in_reading_order() {
    let markdown = "Opened !243 for #17, see https://ci.example.org/run/7.\n";
    assert_eq!(
        links_with(markdown, Some(GITLAB)),
        vec![
            link(0, "!243", GITLAB_MR),
            link(0, "#17", GITLAB_ISSUE),
            link(0, RUN, RUN),
        ]
    );
    // Without a remote they are text, and what is no reference stays text.
    assert_eq!(links_with(markdown, None), vec![link(0, RUN, RUN)]);
    assert_eq!(links_of(markdown), vec![link(0, RUN, RUN)]);
    assert!(links_with("a#17 and # 17 and #fff", Some(GITLAB)).is_empty());
}

#[test]
fn a_reference_in_a_link_an_address_or_a_code_block_is_none() {
    let markdown = "See [!243](https://example.org/vte) and [#17](file:///etc/passwd), \
                    https://example.org/(#18)\n\n\
                    ```\n#19 !20\n```\n";
    assert_eq!(
        links_with(markdown, Some(GITLAB)),
        vec![
            link(0, "!243", DOCS),
            link(0, "https://example.org/(#18)", "https://example.org/(#18)"),
        ]
    );
}

#[test]
fn only_an_answer_of_the_agent_that_names_a_reference_needs_the_remote() {
    assert!(names_references(&answer("Opened !243.")));
    assert!(!names_references(&answer("Nothing to open here, #fff.")));
    // What the user typed is not looked at, nor the tools.
    let content = session(vec![
        user("look at !243"),
        agent(vec![tool("Bash", "glab mr view !243"), text("Done.")]),
    ]);
    assert!(!names_references(&content));
}

#[gpui::test]
fn a_reference_in_an_answer_shows_its_address_and_opens_it(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    panel.update(cx, |panel, cx| {
        panel.set_remote(Some(GITLAB.to_owned()), cx)
    });
    show(&panel, cx, answer("Opened !243 for #17."));
    assert_eq!(links(&panel, cx), [GITLAB_MR, GITLAB_ISSUE]);

    point_at(cx, "agent-panel-link-0");
    assert_eq!(target(&panel, cx).as_deref(), Some(GITLAB_MR));
    assert!(shown(cx, "agent-panel-target"));
    assert!(!shown(cx, "agent-panel-target-differs"));
    // Nothing was opened by pointing.
    assert!(events.borrow().is_empty());

    click(cx, "agent-panel-link-1");
    assert_eq!(
        *events.borrow(),
        [AgentPanelEvent::LinkChosen(GITLAB_ISSUE.to_owned())]
    );
}

#[gpui::test]
fn the_references_follow_the_remote_the_owner_tells(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(&panel, cx, answer("Opened !243 for #17."));
    // Without a remote: text, and nothing to click.
    assert_eq!(links(&panel, cx), Vec::<String>::new());
    assert!(!shown(cx, "agent-panel-link-0"));

    // The remote arrives after the answer.
    panel.update(cx, |panel, cx| {
        panel.set_remote(Some(GITLAB.to_owned()), cx)
    });
    cx.run_until_parked();
    assert_eq!(links(&panel, cx), [GITLAB_MR, GITLAB_ISSUE]);
    assert!(shown(cx, "agent-panel-link-0"));

    // Another remote: GitHub has no merge requests.
    panel.update(cx, |panel, cx| {
        panel.set_remote(Some(GITHUB.to_owned()), cx)
    });
    cx.run_until_parked();
    assert_eq!(
        links(&panel, cx),
        ["https://github.com/owner/repo/issues/17"]
    );

    // And none again.
    panel.update(cx, |panel, cx| panel.set_remote(None, cx));
    cx.run_until_parked();
    assert_eq!(links(&panel, cx), Vec::<String>::new());
    assert!(events.borrow().is_empty());
}

// A manager: how many subagents it runs and what it waits for.

#[test]
fn what_the_agent_waits_for_comes_before_what_its_file_says() {
    let waits_for = |waits_for| Manager {
        subagents: 2,
        waits_for,
    };
    for file in [
        PanelState::Working,
        PanelState::Waiting,
        PanelState::Done,
        PanelState::Unknown,
    ] {
        // Nothing to wait for: the file says it.
        assert_eq!(shown_state(file, waits_for(None)), file);
        // A manager that waits for its subagents works, also after its
        // turn ended in the file.
        assert_eq!(
            shown_state(file, waits_for(Some(WaitsFor::Subagents))),
            PanelState::Working
        );
        // A permission or an input: it waits for the user.
        for asked in [WaitsFor::Permission, WaitsFor::Input] {
            assert_eq!(
                shown_state(file, waits_for(Some(asked))),
                PanelState::Waiting
            );
        }
    }
}

#[gpui::test]
fn the_head_says_how_many_subagents_run_and_what_the_agent_waits_for(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(
        &panel,
        cx,
        PanelContent {
            state: PanelState::Done,
            ..answer("I started three subagents.")
        },
    );
    // Nothing to say: no words.
    assert!(!shown(cx, "agent-panel-manager"));

    // Its turn is over, its subagents run: it works, and no lamp is lit.
    let manager = Manager {
        subagents: 3,
        waits_for: Some(WaitsFor::Subagents),
    };
    panel.update(cx, |panel, cx| panel.set_manager(manager, cx));
    cx.run_until_parked();
    assert_eq!(panel.read_with(cx, |panel, _| panel.manager()), manager);
    let strip = bounds(cx, "agent-panel-strip");
    assert!(inside(bounds(cx, "agent-panel-manager"), strip));
    assert!(shown(cx, "agent-panel-state"));
    assert_eq!(lit(cx, WAITING), 0);
    assert_eq!(lit(cx, WAITING_SURFACE), 0);
    assert_eq!(manager.words().as_deref(), Some("waits for 3 subagents"));

    // A subagent asks for a permission: the user is waited for.
    let asks = Manager {
        subagents: 3,
        waits_for: Some(WaitsFor::Permission),
    };
    panel.update(cx, |panel, cx| panel.set_manager(asks, cx));
    cx.run_until_parked();
    assert!(shown(cx, "agent-panel-manager"));
    assert_eq!(lit(cx, WAITING), 1);

    // Back to nothing: the words go.
    panel.update(cx, |panel, cx| panel.set_manager(Manager::default(), cx));
    cx.run_until_parked();
    assert!(!shown(cx, "agent-panel-manager"));
    assert_eq!(lit(cx, WAITING), 0);
}

/// The head takes what the hooks told of the agent before what its session
/// file says (docs/SPEC.md, "Manager mit Unteragenten", "Hooks über SSH"):
/// over SSH the file may say nothing known while the hooks say it waits.
#[gpui::test]
fn the_head_takes_the_state_the_hooks_told_before_that_of_the_file(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(
        &panel,
        cx,
        PanelContent {
            state: PanelState::Unknown,
            ..answer("Which one do you mean?")
        },
    );
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.shown_state()),
        Some(PanelState::Unknown)
    );
    assert_eq!(lit(cx, WAITING), 0);

    // The hooks tell that it waits: the head says so, with the lamp.
    panel.update(cx, |panel, cx| {
        panel.set_told(Some(PanelState::Waiting), cx)
    });
    cx.run_until_parked();
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.shown_state()),
        Some(PanelState::Waiting)
    );
    assert_eq!(lit(cx, WAITING), 1);

    // Done by the hooks, while the file still says nothing known.
    panel.update(cx, |panel, cx| panel.set_told(Some(PanelState::Done), cx));
    cx.run_until_parked();
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.shown_state()),
        Some(PanelState::Done)
    );
    assert_eq!(lit(cx, WAITING), 0);

    // Nothing told any more: the file's state again.
    panel.update(cx, |panel, cx| panel.set_told(None, cx));
    cx.run_until_parked();
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.shown_state()),
        Some(PanelState::Unknown)
    );
}
