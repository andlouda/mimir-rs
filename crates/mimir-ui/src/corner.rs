//! The corner of the window: the first part of the strip at its top, over
//! the sidebar (`docs/SPEC.md`, "Fensterleiste und Tabs der Agenten", "Die
//! Ecke").
//!
//! The strip is split. Its corner is the nameplate of the desk: as wide as
//! the sidebar under it, with the mark and the name of Mimir, so that the
//! column of the sidebar runs up to the top edge of the window as one
//! piece. Right of it, over the panes alone, stand the tabs of the agents
//! (`crate::agent_tabs`).
//!
//! ```text
//! with the sidebar                      without it
//! | (m) Mimir [dev]     ◧ | 1 ○ name    | (m) | [dev] ● 2  1 ○ name
//!   the mark, the name,     the tabs      the mark alone; behind it which
//!   which Mimir this is,                  Mimir this is, and the lamp of
//!   and the control that                  the sidebar as a number while
//!   puts the sidebar away                 somebody waits
//! ```
//!
//! # Which Mimir this is
//!
//! The name of an instance beside the user's own and the word for a run a
//! test drives stood in the title of the window, on the system's bar. A
//! compositor can hide that bar without Mimir hearing of it, and a Mimir
//! for tests must never look like the user's own. So both stand in the
//! corner at all times, filled, whoever draws the bar of the window
//! ([`Identity`], [`plates`]). In a narrow corner the name of the program
//! gives way first ([`shows_word`]): the mark says it. Then the name of
//! the instance is cut; the word for a test never is. Resting on them says
//! the whole title.
//!
//! # Nothing the sidebar alone showed is lost
//!
//! Without the sidebar the corner is the mark alone, and a click on it
//! brings the sidebar back. What the sidebar said and nothing else did
//! comes to the strip then: every pane has a tab (the owner of the strip
//! sees to that), and while somebody waits the lamp of the sidebar stands
//! behind the mark as a number and leads to the inbox ([`lamp`]).
//!
//! # The mark is drawn sharp
//!
//! Its picture has 64 pixels. It is drawn at 16, 32 or 64 pixels of the
//! screen, never at a size between ([`logo_side`]): the size follows the
//! height of the row, not the size of the text.
//!
//! # The corner never hides a lamp
//!
//! The corner is as wide as the sidebar, and the sidebar may be wider than
//! half a window that was made narrower since. The tabs keep the room for
//! one slot and the count of the others ([`TABS_LEAST`]): the corner is
//! then narrower than the sidebar ([`width`]).
//!
//! Nothing here keeps state or takes the keyboard. The owner (the
//! workspace, `workspace/corner.rs`) puts its handlers on what it gets
//! from here and decides what a click leads to.

use gpui::{div, img, prelude::*, px, rgb, Div, Pixels, Stateful};
use rust_i18n::t;

use crate::agent_tabs;
use crate::shortcuts;
use crate::sidebar::{self, NAME};
use crate::tags;
use crate::theme::{
    m, AgentState, GAP, INDENT, LINE, ON_LAMP, PAD, PAD_SMALL, ROW_HEIGHT, SURFACE, SURFACE_RAISED,
    TEXT, TEXT_MUTED, WAITING,
};
use crate::window_bar::Framing;

/// One cell of the terminal's type in pixels at the default text size, as
/// the chrome counts it.
const CELL: f32 = INDENT / 2.;
/// How wide the control is that puts the sidebar away: as wide as a row is
/// high, like a control of the window at the other end of the strip.
pub const CONTROL: f32 = ROW_HEIGHT;
/// The sign of that control: a window whose left column is filled. A glyph
/// of the terminal's typeface, like the signs of the window's controls.
pub const TOGGLE_SIGN: &str = "\u{25e7}";
/// Between the two plates, and between the mark, the plates and the lamp
/// where the sidebar is put away.
pub const BESIDE: f32 = PAD_SMALL;
/// How wide the hairline at the end of the corner is: a pixel at every
/// text size, like every hairline.
const HAIRLINE: f32 = GAP;
/// The sides the mark is drawn at, in pixels of the screen: the 64 of its
/// picture divided by a whole number, from the largest.
const LOGO_SIDES: [f32; 3] = [64., 32., 16.];
/// The air the mark keeps above and below it in its row, in pixels.
const LOGO_AIR: f32 = 2.;

/// The least room the corner leaves the tabs, at the default text size: a
/// slot for who waits and the count of the tabs without one, and a pixel
/// more, so that rounding never costs that slot.
pub const TABS_LEAST: f32 =
    agent_tabs::TAB_LEAST + agent_tabs::TAB_GAP + agent_tabs::MORE_WIDTH + 1.;

/// What a Mimir that is not the user's own at work says of itself.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Identity {
    /// What the first plate says: the name of the instance. Where a title
    /// says more than the name of the program and nobody said which part
    /// of it is that name, all of the title.
    pub name: Option<String>,
    /// A test drives this run.
    pub test: bool,
    /// The whole title of the window, as the system's bar shows it: said
    /// on hover.
    pub title: Option<String>,
}

impl Identity {
    /// What the framing of the window says of this Mimir.
    pub fn of(framing: &Framing) -> Self {
        // Nothing a title says beyond the name of the program is ever
        // lost: one of which nobody named the parts stands there whole.
        let whole = framing.title.clone().filter(|_| !framing.test_mode);
        Self {
            name: framing.instance.clone().or(whole),
            test: framing.test_mode,
            title: framing.title.clone(),
        }
    }

    /// Whether there is anything to say: the user's own Mimir at work says
    /// nothing.
    pub fn says_more(&self) -> bool {
        self.name.is_some() || self.test
    }

    /// How wide the plates are with the name whole, at the default text
    /// size; nothing where there is none.
    pub fn width(&self) -> f32 {
        let name = self.name.as_deref().map(plate_width);
        let test = self.test.then(|| plate_width(&test_word()));
        match (name, test) {
            (Some(name), Some(test)) => name + BESIDE + test,
            (Some(only), None) | (None, Some(only)) => only,
            (None, None) => 0.,
        }
    }

    /// What the plates say while the pointer rests on them, a line each:
    /// the whole title, then in Mimir's own words what it means.
    pub fn hover_lines(&self) -> Vec<String> {
        let mut lines: Vec<String> = self.title.clone().into_iter().collect();
        if self.name.is_some() {
            lines.push(t!("corner.instance_about").into_owned());
        }
        if self.test {
            lines.push(t!("corner.test_about").into_owned());
        }
        lines
    }
}

/// The word on the plate of a run a test drives, short enough to stand
/// whole in the narrowest corner.
pub fn test_word() -> String {
    t!("corner.test_mode").into_owned()
}

/// How wide a plate with these words is, at the default text size.
fn plate_width(words: &str) -> f32 {
    words.chars().count() as f32 * CELL + 2. * PAD_SMALL
}

/// The side the mark is drawn at in a row this high, in pixels: the largest
/// of 16, 32 and 64 pixels of the screen that leaves air above and below
/// it, and 16 where none does. `scale_factor`: how many pixels of the
/// screen one pixel of the window is.
pub fn logo_side(row: f32, scale_factor: f32) -> f32 {
    let factor = if scale_factor.is_finite() && scale_factor > 0. {
        scale_factor
    } else {
        1.
    };
    let room = row - 2. * LOGO_AIR;
    LOGO_SIDES
        .into_iter()
        .map(|on_screen| on_screen / factor)
        .find(|side| *side <= room)
        .unwrap_or(LOGO_SIDES[LOGO_SIDES.len() - 1] / factor)
}

/// How wide the corner is over a sidebar this wide, in pixels: as wide as
/// the sidebar, so that the hairline at its end is the edge of the sidebar
/// drawn on to the top of the window. No wider than `spare`, what the
/// window has left beside the least room of the tabs and what stands at the
/// end of the strip, and never narrower than the square of the mark.
pub fn width(sidebar: f32, spare: f32, square: f32) -> f32 {
    sidebar.min(spare).max(square)
}

/// Whether the name of the program has room in a corner this wide, beside
/// the mark, the plates with the name of the instance whole, and the
/// control. It is the first to give way: the mark says the same. `width`
/// and `logo` (the side of the mark) in measures of the default text size.
pub fn shows_word(width: f32, logo: f32, identity: &Identity) -> bool {
    let word = PAD + NAME.chars().count() as f32 * CELL;
    let plates = behind(PAD, identity.width());
    width >= PAD + logo + word + plates + CONTROL + HAIRLINE
}

/// How much of the strip the corner takes where the sidebar is put away, in
/// measures of the default text size: the square of the mark (`square`, its
/// side), which Mimir this is, and the lamp. None of them gives way to a
/// tab.
pub fn folded_width(square: f32, identity: &Identity, waiting: usize) -> f32 {
    let lamp = if waiting > 0 { lamp_width(waiting) } else { 0. };
    square + behind(BESIDE, identity.width()) + behind(BESIDE, lamp)
}

/// The room of something this wide with the gap before it; none for what
/// is not there.
fn behind(gap: f32, width: f32) -> f32 {
    if width > 0. {
        gap + width
    } else {
        0.
    }
}

/// The mark of Mimir at this side, in pixels.
pub fn mark(side: f32) -> impl IntoElement {
    img(sidebar::logo())
        .debug_selector(|| "corner-logo".into())
        .size(px(side))
        .flex_none()
}

/// The name of the program, behind the mark.
pub fn word() -> Div {
    div()
        .debug_selector(|| "corner-word".into())
        .flex_none()
        .ml(m(PAD))
        .whitespace_nowrap()
        .child(NAME)
}

/// The plates that say which Mimir this is: the name of the instance and
/// the word for a run a test drives, each filled, in the look the name of
/// an instance had in the sidebar. Nothing for the user's own Mimir at
/// work.
///
/// `whole`: the name stands whole, whatever room there is (where the
/// sidebar is put away); else it is cut with the sign of a cut where the
/// corner is narrow. The word for a test is never cut. Resting on them
/// says the whole title.
pub fn plates(identity: &Identity, whole: bool) -> Option<Stateful<Div>> {
    if !identity.says_more() {
        return None;
    }
    let plate = || {
        div()
            .px(m(PAD_SMALL))
            .bg(rgb(TEXT))
            .text_color(rgb(SURFACE))
    };
    let name = identity.name.clone().map(|name| {
        let named = plate().debug_selector(|| "corner-instance".into());
        if whole {
            named.flex_none().whitespace_nowrap().child(name)
        } else {
            named.min_w_0().truncate().child(name)
        }
    });
    let test = identity.test.then(|| {
        plate()
            .debug_selector(|| "corner-test".into())
            .flex_none()
            .whitespace_nowrap()
            .child(test_word())
    });
    let both = div()
        .id("corner-identity")
        .debug_selector(|| "corner-identity".into())
        .flex()
        .items_center()
        .gap(m(BESIDE))
        .children(name)
        .children(test)
        .tooltip(tags::hover(identity.hover_lines()));
    Some(if whole {
        both.flex_none()
    } else {
        both.min_w_0()
    })
}

/// What the control of the sidebar says while the pointer rests on it, a
/// line each: what a click does, the keys that do the same, and what the
/// strip shows while the sidebar is away. `shown`: the sidebar is there,
/// and a click puts it away.
pub fn toggle_lines(shown: bool) -> Vec<String> {
    let does = if shown {
        t!("corner.hide_sidebar")
    } else {
        t!("corner.show_sidebar")
    };
    let mut lines = vec![does.into_owned()];
    // The keys the list of the shortcuts has for the same.
    let keys = shortcuts::all()
        .iter()
        .find(|shortcut| shortcut.label == "keys.toggle_sidebar")
        .map(|shortcut| shortcuts::display(shortcut.keys));
    lines.extend(keys);
    lines.push(t!("corner.every_pane_a_tab").into_owned());
    lines
}

/// The control at the end of the corner that puts the sidebar away: its
/// sign in a square as wide as the strip is high, muted, raised under the
/// pointer, with its words on hover. The owner puts its handlers on it.
pub fn toggle() -> Stateful<Div> {
    div()
        .id("corner-toggle")
        .debug_selector(|| "corner-toggle".into())
        .w(m(CONTROL))
        .h_full()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .text_color(rgb(TEXT_MUTED))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
        .child(TOGGLE_SIGN)
        .tooltip(tags::hover(toggle_lines(true)))
}

/// The hairline at the end of the corner: the edge of the sidebar, drawn on
/// to the top of the window. It lies over the last pixel of the corner,
/// which has to be `relative` for it. A line of its own and no border of
/// the corner: GPUI paints a border as a rectangle over the whole element,
/// and where the window is drawn in software every painted pixel costs.
pub fn hairline() -> Div {
    div()
        .debug_selector(|| "corner-edge".into())
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .w(px(HAIRLINE))
        .bg(rgb(LINE))
}

/// The corner where the sidebar is put away: a square as wide as the strip
/// is high (`row`) with the mark alone, and the hairline that sets it apart
/// from the first tab. All of it is the control that brings the sidebar
/// back; the owner puts its handlers on it.
pub fn folded(row: Pixels, logo: f32) -> Stateful<Div> {
    div()
        .id("corner")
        .debug_selector(|| "corner".into())
        .relative()
        .w(row)
        .h_full()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|style| style.bg(rgb(SURFACE_RAISED)))
        .child(mark(logo))
        .child(hairline())
        .tooltip(tags::hover(toggle_lines(false)))
}

/// What the lamp says: the mark of who waits, and how many do.
fn lamp_words(waiting: usize) -> String {
    format!("{} {waiting}", AgentState::Waiting.mark())
}

/// How wide the lamp is, at the default text size.
pub fn lamp_width(waiting: usize) -> f32 {
    lamp_words(waiting).chars().count() as f32 * CELL + 2. * PAD_SMALL
}

/// The lamp of the sidebar where the sidebar is put away: a lit tile with
/// the number of the agents that wait for the user, and on hover the words
/// the lamp of the sidebar says. Nothing while nobody waits: the corner is
/// dark until it is needed. The owner puts its handler on it; it leads to
/// the inbox, as the lamp of the sidebar does.
pub fn lamp(waiting: usize) -> Option<Stateful<Div>> {
    (waiting > 0).then(|| {
        div()
            .id("corner-lamp")
            .debug_selector(|| "corner-lamp".into())
            .flex_none()
            .px(m(PAD_SMALL))
            .whitespace_nowrap()
            .bg(rgb(WAITING))
            .text_color(rgb(ON_LAMP))
            .cursor_pointer()
            .child(lamp_words(waiting))
            .tooltip(tags::hover(vec![sidebar::lamp_text(waiting)]))
    })
}
