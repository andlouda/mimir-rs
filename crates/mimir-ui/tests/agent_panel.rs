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

#[path = "agent_panel/addresses.rs"]
mod addresses;
#[path = "agent_panel/code_blocks.rs"]
mod code_blocks;
#[path = "agent_panel/following_links.rs"]
mod following_links;
#[path = "agent_panel/head.rs"]
mod head;
#[path = "agent_panel/keyboard.rs"]
mod keyboard;
#[path = "agent_panel/references.rs"]
mod references;
#[path = "agent_panel/scrolling.rs"]
mod scrolling;
#[path = "agent_panel/selecting.rs"]
mod selecting;
#[path = "agent_panel/wording.rs"]
mod wording;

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
