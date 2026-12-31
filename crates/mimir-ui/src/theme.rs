//! The look of Mimir: colours, type and measures in one place.
//!
//! # What the design is for
//!
//! Mimir is the desk of someone who keeps watch over several coding agents
//! on remote machines. Two things have to be readable at a glance: what the
//! programs wrote, and which agent waits for a decision. The rules come from
//! control rooms, where a panel stays dark as long as nothing needs a hand.
//!
//! - **Dark panel.** While every agent works or is done, nothing on the
//!   screen has a colour of its own. Working and done differ by their mark
//!   and by how bright their text is, not by a hue.
//! - **Two lamps.** Amber ([`WAITING`]) means "an agent waits for you",
//!   red ([`FAILED`]) means "something failed or was refused". Neither is
//!   ever used for anything else: not for focus, not for selection, not for
//!   a search match, not for a button. Where a lamp is lit, there is
//!   something to do.
//! - **A lamp is a lit tile, not a dot.** What waits is shown as dark text on
//!   the lamp's colour ([`WAITING`] behind [`ON_LAMP`]), the way a tile on an
//!   annunciator panel lights up. This is the one loud thing in the whole
//!   interface; everything around it stays quiet.
//! - **State has a shape as well.** The marks of [`AgentState`] differ, so
//!   that a state is readable without telling colours apart.
//! - **The terminal is the content.** Chrome is one step lighter than the
//!   terminal's background and set apart by hairlines: no boxes around
//!   things, no shadows, no gradients, no rounded cards.
//! - **Large areas are not painted twice, and the largest not at all.** On
//!   the Raspberry Pi every pixel is drawn by the processor, on every key
//!   press. The panes are black like the cleared window and paint no
//!   background there; chrome that covers much room has to earn it.
//! - **One grid.** Chrome is set in the terminal's own typeface and size, a
//!   row of chrome is as high as a row of the terminal plus its padding.
//!   What chrome shows is mostly literal anyway: paths, branches, commands.
//!   The second typeface is for prose only: an agent's answer, a notice that
//!   explains something.
//! - **Focus is quiet.** The pane with the keyboard has a lighter header and
//!   brighter text. A control with the keyboard has an outline in [`TEXT`].
//! - **Words are plain.** Sentence case, no labels in capitals, no facts
//!   strung together with dots or dashes, no arrows on buttons. A button
//!   says what happens ("Einmal erlauben"), an empty list says what would
//!   be in it. Text comes from the translation files, never from code.
//! - **What is to be approved is shown exactly.** A command an agent wants
//!   to run is never cut short where the user decides about it, and
//!   characters that do not show are made visible.
//!
//! # Where things are
//!
//! ```text
//! +--------------+----------------------------------+------------------+
//! | 2 warten     | title of the pane        state   | Antwort  Zustand |
//! |--------------|----------------------------------|  Zeitleiste      |
//! | host         |                                  |------------------|
//! |   ~/dir      |  terminal                        |                  |
//! |     branch   |                                  |  the answer of   |
//! |     branch   +-----------------+----------------+  the agent in    |
//! | host         | title           | title          |  the active pane |
//! |   ~/dir      |-----------------|----------------|                  |
//! |     branch   |  terminal       |  terminal      |                  |
//! +--------------+-----------------+----------------+------------------+
//!   sidebar        panes                              panel
//! ```
//!
//! The sidebar lists agents by host and directory; its first row is the
//! lamp that says how many wait. The panel on the right belongs to the
//! agent in the active pane, or shows the inbox: everyone who waits, over
//! all hosts, with the last tool each called and its exact command. Both
//! sides can be closed; the panes take the room.
//!
//! The terminal's own sixteen colours and its background are not here: they
//! belong to the grid (`mimir_term::palette`), because the core answers the
//! colour queries of programs from them.
//!
//! Every colour is `0xRRGGBB` for `gpui::rgb`, or `0xRRGGBBAA` for
//! `gpui::rgba` where the name ends in `_VEIL`.
//!
//! # The text size
//!
//! The user chooses how large the text is ([`TextSize`], docs/SPEC.md,
//! "Schriftgröße"), and every measure follows in the ratio of that size to
//! [`TEXT_SIZE`]. The constants here stay the measures at the default size,
//! so that what is said about them stays true there.
//!
//! The scale lives in one place: the rem size of the window. GPUI resolves a
//! length in rems against `Window::rem_size` while it lays out, and
//! [`apply_text_size`] sets it to [`REM`] times the scale and has the
//! window drawn again. That is how a choice applies at once, without a
//! context handed to every function that builds an element. At the default
//! size the rem is [`REM`], GPUI's own, and a measure `x` in rems is
//! `x / 16 * 16`, which is `x` exactly in floating point: Mimir is pixel for
//! pixel what it was before the setting.
//!
//! There are two kinds of measure:
//!
//! - **Flowing measures** (paddings, gaps, widths of columns, sizes of
//!   type, line heights) are written [`m`]`(VALUE)` where they used to be
//!   `px(VALUE)`. GPUI snaps every such length to whole device pixels
//!   while it lays out, and a line height to whole pixels as well, so the
//!   rows of text stay sharp.
//! - **Raster measures** that code computes with in pixels, outside of
//!   layout (the header of a pane, whose buttons the workspace places
//!   itself; the cells of the terminal; the height of a menu that is kept
//!   inside its pane) use [`raster`]`(VALUE, scale)` with the scale of the
//!   window ([`scale`]) or of the size ([`TextSize::scale`]): whole logical
//!   pixels, computed the same way wherever the same row is measured.
//!
//! Hairlines (borders, [`GAP`]) stay one pixel at every size: a thicker line
//! would read as a frame. Widths the user dragged (sidebar, agent panel)
//! stay as dragged; what no longer fits in them is cut short as in a narrow
//! window.

use gpui::{px, rems, Pixels, Rems, Window};
use serde::{Deserialize, Serialize};

pub mod space;
pub use space::{
    BUTTON_PAD, CONTROL_CLEAR, CONTROL_GAP, HIT_MIN, SPACE_APART, SPACE_NEAR, SPACE_ROOMY,
    SPACE_TIGHT, SPACE_WIDE,
};

/// The background of the terminal, as `mimir_term::palette` has it. Chrome
/// colours are chosen against it. It is black and nothing else, because a
/// cleared window is black: where Mimir draws in software it leaves the
/// background of the panes unpainted, and typing shows twice as fast.
pub const GROUND: u32 = 0x000000;
/// Chrome at rest: the header of a pane without the keyboard, the sidebar,
/// the panel, an open menu.
pub const SURFACE: u32 = 0x151a22;
/// Chrome that is picked out: the header of the pane with the keyboard, a
/// row under the pointer, the chosen row of a list or a menu.
pub const SURFACE_RAISED: u32 = 0x1f2630;
/// Hairlines: dividers between panes, between sidebar, panes and panel,
/// the border of a menu.
pub const LINE: u32 = 0x2b3340;
/// The rule that opens a section of a page: as bright as faint text and no
/// hue of its own, so that a page shows where its sections begin before a
/// word of it is read (`crate::page_parts`). Every other line of a page is
/// a hairline in [`LINE`].
pub const HEAD_RULE: u32 = TEXT_FAINT;

/// Text that is read: the title of the active pane, entries, answers.
pub const TEXT: u32 = 0xd0d4dc;
/// Text that accompanies: titles of other panes, paths, durations.
pub const TEXT_MUTED: u32 = 0x8b93a1;
/// Text that is there if looked for: entries that cannot be chosen, hints,
/// what an empty list says.
pub const TEXT_FAINT: u32 = 0x5f6876;

/// The amber lamp: an agent waits for the user. Used for nothing else.
pub const WAITING: u32 = 0xf2b14c;
/// The red lamp: something failed or was refused. Used for nothing else.
pub const FAILED: u32 = 0xe5604f;
/// Text on a lit lamp of either colour.
pub const ON_LAMP: u32 = 0x14100a;
/// Behind a longer text that belongs to a lit amber lamp, such as the
/// question before a paste or the request of an agent.
pub const WAITING_SURFACE: u32 = 0x2b2110;
/// Behind a longer text that belongs to a lit red lamp, such as a notice
/// about a failure.
pub const FAILED_SURFACE: u32 = 0x33181a;

/// Behind selected cells of the terminal and selected text elsewhere.
pub const SELECTION: u32 = 0x30445c;
/// Behind a place a search found. The place the search stands on has a
/// frame in [`TEXT`] as well.
pub const MATCH: u32 = 0x3f4a5a;
/// Laid over the half of a pane that a dragged pane would take.
pub const DROP_VEIL: u32 = 0xd0d4dc2e;
/// The cursor of the terminal, with the character under it still readable.
pub const CURSOR_VEIL: u32 = 0xd0d4dc80;

/// The typeface of the terminal and of all chrome: titles, rows, buttons,
/// and everything that is typed or copied literally.
pub const MONO_FONT: &str = "DejaVu Sans Mono";
/// The typeface of prose: an agent's answer, a notice that explains. Both
/// families come with the package `fonts-dejavu-core`, which the build
/// instructions list.
pub const PROSE_FONT: &str = "DejaVu Sans";

/// Type sizes and line heights in pixels.
///
/// The terminal and the chrome share one size.
pub const TEXT_SIZE: f32 = 14.;
pub const TEXT_LINE: f32 = 18.;
/// Durations, counts, key hints: what stands beside something else.
pub const TEXT_SMALL: f32 = 12.;
/// Prose is as large as the terminal's text and gets more air.
pub const PROSE_SIZE: f32 = 14.;
pub const PROSE_LINE: f32 = 21.;
/// The heading of a prose text. There is one step up, not a ladder.
pub const PROSE_HEADING: f32 = 17.;

/// Measures in pixels.
///
/// A row of chrome: a terminal row with three pixels above and below.
pub const ROW_HEIGHT: f32 = 24.;
/// The gap between panes; the hairline is [`LINE`] showing through.
pub const GAP: f32 = 1.;
/// Between the edge of a surface and its text. A step of the one scale of
/// room ([`space`]), under the name chrome always had for it.
pub const PAD: f32 = 8.;
/// Between things that belong together. The first step of that scale.
pub const PAD_SMALL: f32 = 4.;
/// One step of indentation in a list, two cells of the terminal's type.
pub const INDENT: f32 = 17.;
/// The sidebar at first: 22 cells of the terminal's type. Its edge can be
/// dragged.
pub const SIDEBAR_WIDTH: f32 = 186.;
/// The least the sidebar is ever restored to: room for a mark and a few
/// characters. How far its edge can be dragged also counts the widest mark
/// that never gives way (`sidebar::least_width`).
pub const SIDEBAR_MIN_WIDTH: f32 = 96.;
/// The only rounding there is, for lamps, buttons and menus. Surfaces are
/// square.
pub const RADIUS: f32 = 2.;

/// The rem size of a GPUI window at the default text size, in pixels.
pub const REM: f32 = 16.;

/// How large the text is, in pixels: one of [`TextSize::STEPS`].
///
/// In the settings file it is written as the number of pixels
/// (`"text_size": 16`); any other number makes the file invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub struct TextSize(u8);

impl TextSize {
    /// Every size there is, from the smallest. Each one is tested; a free
    /// number would not be.
    pub const STEPS: [TextSize; 5] = [
        TextSize(12),
        TextSize(14),
        TextSize(16),
        TextSize(18),
        TextSize(20),
    ];
    /// The size Mimir starts with: [`TEXT_SIZE`].
    pub const DEFAULT: TextSize = TextSize(14);

    /// The step of this many pixels, if there is one.
    pub fn from_pixels(pixels: u32) -> Option<Self> {
        Self::STEPS
            .into_iter()
            .find(|step| u32::from(step.0) == pixels)
    }

    /// How many pixels the text is high.
    pub const fn pixels(self) -> u8 {
        self.0
    }

    /// How much larger every measure is than at the default size: exactly
    /// 1 at the default.
    pub fn scale(self) -> f32 {
        f32::from(self.0) / TEXT_SIZE
    }

    /// The rem size of the window at this size.
    pub fn rem_size(self) -> Pixels {
        px(REM * self.scale())
    }
}

impl Default for TextSize {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl TryFrom<u32> for TextSize {
    type Error = String;

    fn try_from(pixels: u32) -> Result<Self, Self::Error> {
        Self::from_pixels(pixels)
            .ok_or_else(|| format!("text_size {pixels} is none of the sizes 12, 14, 16, 18 and 20"))
    }
}

impl From<TextSize> for u32 {
    fn from(size: TextSize) -> Self {
        u32::from(size.0)
    }
}

/// A flowing measure: `value` pixels at the default size, in the ratio of
/// the chosen size otherwise. Use it where a style takes a length, in the
/// place of `px(value)`.
pub fn m(value: f32) -> Rems {
    rems(value / REM)
}

/// The scale of the text size the window is drawn at: exactly 1 at the
/// default size.
pub fn scale(window: &Window) -> f32 {
    f32::from(window.rem_size()) / REM
}

/// A raster measure: `value` pixels at the default size, scaled and rounded
/// to whole pixels. Use it where code computes with a measure in pixels and
/// where the same row has to be as high wherever it is measured.
pub fn raster(value: f32, scale: f32) -> Pixels {
    px((value * scale).round())
}

/// Draws the window at this text size from the next frame on: every measure
/// in rems follows, and every view is drawn anew.
pub fn apply_text_size(size: TextSize, window: &mut Window) {
    window.set_rem_size(size.rem_size());
    window.refresh();
}

/// What an agent is doing, as the user has to see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentState {
    /// It runs a tool or thinks.
    Working,
    /// It waits for the user: for an approval or for the next prompt.
    Waiting,
    /// It has finished what it was asked to do.
    Done,
    /// It ended with an error, or a call was refused.
    Failed,
}

impl AgentState {
    /// The lamp of the state: its colour, if the state lights one.
    pub const fn lamp(self) -> Option<u32> {
        match self {
            AgentState::Waiting => Some(WAITING),
            AgentState::Failed => Some(FAILED),
            AgentState::Working | AgentState::Done => None,
        }
    }

    /// The colour of the state's mark and text where no lamp is lit.
    pub const fn text(self) -> u32 {
        match self {
            AgentState::Working => TEXT_MUTED,
            AgentState::Done => TEXT,
            AgentState::Waiting => WAITING,
            AgentState::Failed => FAILED,
        }
    }

    /// The mark of the state, so that it does not rest on colour alone: an
    /// open ring while work goes on, a filled disc that asks for attention,
    /// a tick, a cross. All four are in the terminal's typeface.
    pub const fn mark(self) -> &'static str {
        match self {
            AgentState::Working => "\u{25cb}",
            AgentState::Waiting => "\u{25cf}",
            AgentState::Done => "\u{2713}",
            AgentState::Failed => "\u{2715}",
        }
    }
}

/// Which coding agent runs in a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentKind {
    ClaudeCode,
    OpenCode,
}

impl AgentKind {
    /// The name of the product, the same in every language.
    pub const fn name(self) -> &'static str {
        match self {
            AgentKind::ClaudeCode => "Claude Code",
            AgentKind::OpenCode => "OpenCode",
        }
    }
}
