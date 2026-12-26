//! The agent panel: what the coding agent in the active pane said, as
//! formatted text beside its pane (docs/SPEC.md, section "Agent-Panel").
//!
//! # What it is for
//!
//! In a terminal an agent's answer is wrapped by the terminal and reads as
//! plain text: a link cannot be clicked, and code that is copied comes with
//! the line breaks of the screen. The panel shows the same answer as what it
//! is: prose that wraps with the panel, links that can be chosen, code that
//! is copied exactly as the agent wrote it.
//!
//! The panel shows what its owner hands it ([`AgentPanel::set_content`]) and
//! reads nothing itself. It opens nothing either: a link that is chosen is
//! told to the owner ([`AgentPanelEvent::LinkChosen`]).
//!
//! ```text
//! +----------------------------------------------+
//! | Claude Code                          [Close] |  the band: which agent
//! | [* waits for you]  host ~/src/project        |  what it does, and where
//! +----------------------------------------------+
//! | You ------------------- 2026-12-19 14:02 UTC |
//! | > fix the parser, it loses the last byte     |  what the user typed
//! | Claude Code ----------------------- 14:03:07 |
//! | Read  src/parser.rs                          |  a tool call: one line
//! | Bash  cargo test --workspace                 |
//! | The bug is in advance: it reports all bytes  |  the answer: prose
//! | as consumed. See the docs.                   |
//! | rust -------------------------------- [Copy] |
//! | fn feed(&mut self, bytes: &[u8]) {           |  code: the terminal's
//! |     self.advance(bytes);                     |  type, never wrapped
//! | -------------------------------------------- |
//! |                         [New below] [End]    |  while reading further up
//! +----------------------------------------------+
//! | https://example.org/vte                      |  where a link leads
//! +----------------------------------------------+
//! ```
//!
//! # The rules
//!
//! - **The answer first.** The panel opens at the end of the session, where
//!   the newest answer is. What the user typed is quieter than what the
//!   agent said and told apart by its shape: the terminal's typeface behind
//!   a prompt sign. A tool call is one quiet line.
//! - **Follow, but never pull.** While the list shows its end, new content
//!   keeps the end in view. Once the user has scrolled up, nothing moves
//!   under them; a marker under the list leads back, and says so when
//!   something new has arrived. The list takes up following by itself where
//!   it shows its end again.
//! - **Everything is data.** The texts come from an agent, a session file
//!   and a host. A character that does not show, or that turns the writing
//!   around, never reaches the screen or the clipboard ([`cleaned`]); what
//!   is copied is what was seen. Texts are limited in size, and the panel
//!   says what it left out.
//! - **A link shows where it leads before it is opened.** Only addresses on
//!   the web in their plainest form are links ([`is_web_link`]); everything
//!   else stays text. The fixed line at the foot of the panel shows the
//!   address itself, never the words of the link, while the pointer or the
//!   keyboard is on it, and says so when the words name another address.
//!   The keyboard opens only what that line shows.
//! - **A reference is a link to where its remote says.** A merge request or
//!   an issue named by its number (`!243`, `#17`) in an answer is a link
//!   like any other, to the address Mimir made from the Git remote of the
//!   pane whose agent the panel shows ([`AgentPanel::set_remote`],
//!   [`reference_address`]). Without a remote it stays text.
//! - **Only what is seen is laid out.** The turns are a list that builds
//!   the turns in view and a little around them. A session of thousands of
//!   turns costs what its last screen costs.
//!
//! # The keyboard
//!
//! The keys apply only while the panel has the keyboard. Escape asks the
//! owner to close it. Tab walks the links and the copy actions in the order
//! they are read, starting with what is in view; Enter chooses. End goes to
//! the newest answer, Page Up and Page Down read on. One key copies the last
//! answer of the agent as text.
//!
//! The keyboard stays on the panel as a whole: where it is among the links
//! is the panel's own knowledge, so that a turn that is scrolled out of
//! view, and no longer built, cannot take the keyboard with it. It arrives
//! on the action that closes the panel, and on nothing that opens anything.
//!
//! Like the pages, the panel paints no background behind its text: a
//! cleared window is black already, and with software rendering every
//! painted area costs time on each key press.

use std::ops::Range;
use std::time::Duration;

use gpui::{
    actions, div, list, prelude::*, px, rgb, AnyElement, App, Bounds, ClipboardItem, Context, Div,
    ElementId, Entity, EventEmitter, FocusHandle, Focusable, FollowMode, FontWeight,
    GlobalElementId, InspectorElementId, KeyBinding, LayoutId, ListAlignment, ListOffset,
    ListState, MouseButton, MouseDownEvent, Pixels, Position, Style, Subscription, Task,
    WeakEntity, Window,
};
use mimir_core::forge;
use mimir_proto::control::ReferenceKind;
use mimir_proto::hidden::is_emoji_style;
use mimir_proto::WaitsFor;
use mimir_term::links::{hides, MAX_ADDRESS_BYTES};
use mimir_term::{references, Reference, ReferenceSign};
use rust_i18n::t;

use crate::ai_page::{as_data, utc_day, utc_time};
use crate::inbox::command_text::shown_on_one_line;
use crate::markdown::{
    self, stops_of, tidy_links, BlockKind, Document, MarkdownEvent, MarkdownStop, MarkdownView,
    Names, TextLink,
};
use crate::page::{self, Tone};
use crate::shortcuts;
use crate::sidebar::Manager;
use crate::theme::{
    self, m, AgentState, GAP, INDENT, LINE, MONO_FONT, ON_LAMP, PAD, PAD_SMALL, PROSE_FONT,
    PROSE_LINE, PROSE_SIZE, RADIUS, ROW_HEIGHT, SURFACE, SURFACE_RAISED, TEXT, TEXT_FAINT,
    TEXT_LINE, TEXT_MUTED, TEXT_SIZE, TEXT_SMALL, WAITING, WAITING_SURFACE,
};

// What an address on the web is ([`web_addresses`]), which of them may
// leave the panel as a link ([`is_web_link`]), and the sign that stands in
// the place of a character that must not be shown as it is, the sign for
// "something was here" ([`REPLACEMENT`]). The rule is written once, in
// `mimir_term::links`, for the panel and for the panes.
pub use mimir_term::links::{is_web_link, web_addresses, REPLACEMENT};

actions!(
    agent_panel,
    [
        /// Asks the owner to take the panel away.
        Close,
        /// Gives the keyboard to the next link or copy action.
        FocusNext,
        /// Gives the keyboard to the one before.
        FocusPrevious,
        /// Does what a click does on what has the keyboard.
        Press,
        /// Goes to the newest answer and stays with it.
        ToNewest,
        /// Goes to the oldest turn.
        ToOldest,
        /// Scrolls up by a few lines.
        ScrollUp,
        /// Scrolls down by a few lines.
        ScrollDown,
        /// Scrolls up by what the panel shows.
        PageUp,
        /// Scrolls down by what the panel shows.
        PageDown,
        /// Copies the selected text.
        CopySelection,
        /// Copies the last answer of the agent as text.
        CopyAnswer,
    ]
);

const KEY_CONTEXT: &str = "AgentPanel";

/// How long the fixed line says that the answer was copied.
pub const SAID_FOR: Duration = Duration::from_secs(2);
/// The most bytes of one text of the agent that are shown. A longer text is
/// cut there, and the panel says by how much.
pub const MOST_TEXT: usize = 200_000;
/// The most lines of what the user typed that a turn shows: a pasted log is
/// not what the panel is for.
pub const TYPED_LINES: usize = 8;
/// The most characters of one of those lines.
pub const TYPED_COLUMNS: usize = 400;
/// The most bytes an address may have to be a link. A longer one could not
/// be read in the line that shows where a link leads. It is the limit of
/// the rule for addresses, which the panes share.
pub const MOST_TARGET: usize = MAX_ADDRESS_BYTES;

/// Above and below one line of text, so that it is [`ROW_HEIGHT`] high.
const ROW_INSET: f32 = (ROW_HEIGHT - TEXT_LINE) / 2.;
/// How high the fixed line at the foot of the panel is: a row and the
/// hairline above it. An address too long for one line takes more, upwards
/// over the list, so that nothing moves under the pointer.
const FOOT_HEIGHT: f32 = ROW_HEIGHT + GAP;
/// How far an arrow key scrolls.
const SCROLL_STEP: f32 = 3. * TEXT_LINE;
/// How far beyond what is seen the list measures turns. It has to know the
/// height of what lies above to scroll up into it; a turn is measured once.
const OVERDRAW: f32 = 800.;
/// How wide the name of a tool gets at most: 20 cells.
const TOOL_NAME_WIDTH: f32 = INDENT * 10.;
/// The sign before what the user typed, as a shell has it before a command.
/// It is a sign and no word: the same in every language.
const PROMPT_SIGN: &str = ">";

/// The names of links, code blocks and their copy actions for tests; the
/// number that follows counts through the whole session in reading order.
const LINK_NAME: &str = "agent-panel-link-";
const CODE_NAME: &str = "agent-panel-code-";
const COPY_NAME: &str = "agent-panel-copy-";

/// Registers the key bindings of the panel. They apply only while the panel
/// has the keyboard, so Escape in a pane stays input for its program.
pub fn init(cx: &mut App) {
    markdown::init(cx);
    cx.bind_keys([
        KeyBinding::new("escape", Close, Some(KEY_CONTEXT)),
        KeyBinding::new("tab", FocusNext, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrevious, Some(KEY_CONTEXT)),
        KeyBinding::new("enter", Press, Some(KEY_CONTEXT)),
        KeyBinding::new("space", Press, Some(KEY_CONTEXT)),
        KeyBinding::new("end", ToNewest, Some(KEY_CONTEXT)),
        KeyBinding::new("home", ToOldest, Some(KEY_CONTEXT)),
        KeyBinding::new("up", ScrollUp, Some(KEY_CONTEXT)),
        KeyBinding::new("down", ScrollDown, Some(KEY_CONTEXT)),
        KeyBinding::new("pageup", PageUp, Some(KEY_CONTEXT)),
        KeyBinding::new("pagedown", PageDown, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-c", CopySelection, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-c", CopySelection, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-a", CopyAnswer, Some(KEY_CONTEXT)),
    ]);
}

/// What the panel shows, as its owner knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelContent {
    /// What the agent is called, e.g. "Claude Code".
    pub agent: String,
    /// Where it runs: the host and the directory, as the owner words it.
    pub place: String,
    pub state: PanelState,
    /// The oldest first.
    pub turns: Vec<PanelTurn>,
    /// How many entries of the session could not be read.
    pub skipped: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelState {
    Working,
    Waiting,
    Done,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelTurn {
    pub from_user: bool,
    /// Milliseconds since the Unix epoch, if the session says.
    pub time_ms: Option<u64>,
    pub parts: Vec<PanelPart>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelPart {
    /// Markdown, as the agent wrote it.
    Text(String),
    /// A tool the agent called, and on what: the text as the agent wrote
    /// it, not cleaned. The panel makes its one line of it
    /// ([`crate::inbox::command_text::shown_on_one_line`]).
    Tool { name: String, on: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentPanelEvent {
    /// The user wants the panel gone.
    Closed,
    /// The user chose a link. The panel opens nothing itself: its owner
    /// does, and only this event leads to it.
    LinkChosen(String),
    /// The user wants the record of what the agent did ("Verlauf").
    RecordRequested,
}

/// A text of the agent or of the user as the panel takes it in. A line
/// break stays one (two characters that mean one line break become one),
/// and a tab stays a tab: code is copied with it. Every other character
/// that does not show, or that turns the writing around, becomes
/// [`REPLACEMENT`], so that nothing reaches the screen or the clipboard
/// that the user could not see. The two characters that only choose the
/// form of an emoji are left out without a mark: agents write them all the
/// time, and the emoji shows without them.
pub fn cleaned(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\n' | '\t' => clean.push(character),
            '\r' if characters.peek() == Some(&'\n') => {}
            character if is_emoji_style(character) => {}
            character if hides(character) => clean.push(REPLACEMENT),
            character => clean.push(character),
        }
    }
    clean
}

/// What the user typed as a turn shows it, and how many of its lines are
/// left out: the first [`TYPED_LINES`] lines, each cut after
/// [`TYPED_COLUMNS`] characters with a sign that says so.
pub fn typed(text: &str) -> (String, usize) {
    let clean = cleaned(text.trim()).replace('\t', "    ");
    let mut lines = clean.lines();
    let mut shown = String::new();
    for line in lines.by_ref().take(TYPED_LINES) {
        if !shown.is_empty() {
            shown.push('\n');
        }
        match line.char_indices().nth(TYPED_COLUMNS) {
            Some((cut, _)) => {
                shown.push_str(&line[..cut]);
                shown.push('\u{2026}');
            }
            None => shown.push_str(line),
        }
    }
    (shown, lines.count())
}

/// The start of a text that is no longer than `most` bytes, and how many
/// bytes are left out.
fn within(text: &str, most: usize) -> (&str, usize) {
    if text.len() <= most {
        return (text, 0);
    }
    let mut cut = most;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    (&text[..cut], text.len() - cut)
}

/// The stretches of an answer that are links, in reading order: what the
/// answer wrote as a link, and addresses it wrote out, where they lead to
/// the web ([`is_web_link`]).
///
/// A code block is left as it is: it has its copy action. What the answer
/// wrote as a link is judged as a whole by where it leads: its words are
/// never searched for an address of their own, so a link that leads
/// somewhere the panel does not open stays plain text even if its words are
/// an address on the web.
pub fn answer_links(document: &Document) -> Vec<TextLink> {
    answer_links_with_remote(document, None)
}

/// The links of an answer as [`answer_links`] finds them, and with a remote
/// also the references such as `!243` and `#17`, each a link to the address
/// made from the remote and its number ([`reference_address`]). A reference
/// in a link or in an address written out is none.
pub fn answer_links_with_remote(document: &Document, remote: Option<&str>) -> Vec<TextLink> {
    let mut links = Vec::new();
    for (number, block) in document.blocks().iter().enumerate() {
        if matches!(block.kind, BlockKind::Code { .. }) {
            continue;
        }
        for link in &block.links {
            if is_web_link(&link.url) {
                links.push(TextLink {
                    block: number,
                    range: link.range.clone(),
                    url: link.url.clone(),
                });
            }
        }
        let addresses = web_addresses(&block.text);
        for range in addresses.iter().cloned() {
            let written = block
                .links
                .iter()
                .any(|link| link.range.start < range.end && range.start < link.range.end);
            let url = &block.text[range.clone()];
            if !written && is_web_link(url) {
                links.push(TextLink {
                    block: number,
                    range,
                    url: url.to_owned(),
                });
            }
        }
        let Some(remote) = remote else {
            continue;
        };
        for (range, reference) in references(&block.text) {
            let overlaps =
                |other: &Range<usize>| other.start < range.end && range.start < other.end;
            let taken = block.links.iter().any(|link| overlaps(&link.range))
                || addresses.iter().any(overlaps);
            if taken {
                continue;
            }
            if let Some(url) = reference_address(remote, reference) {
                links.push(TextLink {
                    block: number,
                    range,
                    url,
                });
            }
        }
    }
    tidy_links(document, links)
}

/// The address of a reference in the project a remote names: a merge
/// request for `!`, an issue for `#` (on GitHub the address of an issue
/// also leads to the pull request of that number). It is made by
/// `mimir_core::forge` from the remote and the number alone, and it passes
/// [`is_web_link`]. `None` where the remote is not read, its forge is not
/// known or has no such kind.
pub fn reference_address(remote: &str, reference: Reference) -> Option<String> {
    let kind = match reference.sign {
        ReferenceSign::Bang => ReferenceKind::MergeRequest,
        ReferenceSign::Hash => ReferenceKind::Issue,
    };
    forge::reference_address(remote, kind, reference.number)
        .ok()
        .filter(|address| is_web_link(address))
}

/// Whether an answer of the agent in the content names a reference such as
/// `!243`: only then does the panel need the remote of its pane.
pub fn names_references(content: &PanelContent) -> bool {
    content
        .turns
        .iter()
        .filter(|turn| !turn.from_user)
        .flat_map(|turn| turn.parts.iter())
        .any(|part| match part {
            PanelPart::Text(text) => !references(text).is_empty(),
            PanelPart::Tool { .. } => false,
        })
}

/// Whether the words of a link name an address on the web, and another one
/// than the link leads to: `[https://example.org](https://example.net)`.
/// The panel shows where a link leads in any case; of such a link it says
/// in words that the two differ. An address with and without a slash at its
/// end counts as the same.
pub fn names_another_address(words: &str, url: &str) -> bool {
    let named = web_addresses(words);
    let same = |range: &Range<usize>| {
        words[range.clone()].trim_end_matches('/') == url.trim_end_matches('/')
    };
    !named.is_empty() && !named.iter().any(same)
}

/// The mark of a state, so that it does not rest on colour alone. They are
/// the marks of agents everywhere in Mimir; a state that is not known has a
/// question mark, which no other state can be taken for.
pub fn state_mark(state: PanelState) -> &'static str {
    match state {
        PanelState::Working => AgentState::Working.mark(),
        PanelState::Waiting => AgentState::Waiting.mark(),
        PanelState::Done => AgentState::Done.mark(),
        PanelState::Unknown => "?",
    }
}

/// The state the head of the panel shows: what the session file says,
/// unless the core knows better what the agent waits for (from its hooks).
/// A manager that waits for its subagents works, whatever its file says of
/// its ended turn; one that waits for a permission or an input waits for
/// the user, which a file cannot tell.
pub fn shown_state(state: PanelState, manager: Manager) -> PanelState {
    match manager.waits_for {
        Some(WaitsFor::Subagents) => PanelState::Working,
        Some(WaitsFor::Permission | WaitsFor::Input) => PanelState::Waiting,
        None => state,
    }
}

/// What an agent does right now, in words.
pub fn state_words(state: PanelState) -> String {
    match state {
        PanelState::Working => t!("agent_panel.state_working").into_owned(),
        PanelState::Waiting => t!("agent_panel.state_waiting").into_owned(),
        PanelState::Done => t!("agent_panel.state_done").into_owned(),
        PanelState::Unknown => t!("agent_panel.state_unknown").into_owned(),
    }
}

/// How many entries of the session could not be read, as a sentence;
/// nothing if all could.
pub fn skipped_text(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some(t!("agent_panel.skipped_one").into_owned()),
        count => Some(t!("agent_panel.skipped_many", count = count).into_owned()),
    }
}

/// The time of a turn as its head shows it: the time of day in UTC. A time
/// alone does not say which day it belongs to, so the day and the zone
/// stand with it where the turn before is of another day or has no time.
/// Both count in milliseconds from the Unix epoch.
pub fn turn_time(time: u64, before: Option<u64>) -> String {
    let day = utc_day(time);
    let clock = utc_time(time);
    if before.map(utc_day).as_deref() == Some(day.as_str()) {
        clock
    } else {
        t!("agent_panel.time_on_day", day = day, time = clock).into_owned()
    }
}

/// How many lines of what the user typed are not shown, as words.
fn more_lines_text(count: usize) -> String {
    match count {
        1 => t!("agent_panel.typed_more_one").into_owned(),
        count => t!("agent_panel.typed_more_many", count = count).into_owned(),
    }
}

/// How many links, code blocks and tool calls there are, or the numbers of
/// the first ones of a turn among all of the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Counts {
    links: usize,
    codes: usize,
    tools: usize,
}

impl Counts {
    fn plus(self, other: Counts) -> Counts {
        Counts {
            links: self.links + other.links,
            codes: self.codes + other.codes,
            tools: self.tools + other.tools,
        }
    }
}

/// The view of a text of the agent, once its turn was laid out.
struct Shown {
    view: Entity<MarkdownView>,
    /// The names the view was given last.
    names: Names,
    _events: Subscription,
}

/// A text of the agent as the panel made it ready.
struct Answer {
    document: Document,
    /// What of it is a link, in reading order.
    links: Vec<TextLink>,
    /// For each link, whether its words name another address than it leads
    /// to.
    differs: Vec<bool>,
    /// Where the keyboard can be, in reading order.
    stops: Vec<MarkdownStop>,
    /// How many code blocks it has.
    codes: usize,
    /// How many bytes of the text are not shown.
    cut: usize,
    shown: Option<Shown>,
}

impl Answer {
    fn new(text: &str, remote: Option<&str>) -> Self {
        let (text, cut) = within(text, MOST_TEXT);
        let document = Document::parse(&cleaned(text));
        let links = answer_links_with_remote(&document, remote);
        let differs = links
            .iter()
            .map(|link| {
                document
                    .blocks()
                    .get(link.block)
                    .and_then(|block| block.text.get(link.range.clone()))
                    .is_some_and(|words| names_another_address(words, &link.url))
            })
            .collect();
        let stops = stops_of(&document, &links);
        let codes = document
            .blocks()
            .iter()
            .filter(|block| matches!(block.kind, BlockKind::Code { .. }))
            .count();
        Self {
            document,
            links,
            differs,
            stops,
            codes,
            cut,
            shown: None,
        }
    }

    /// The view that shows the text. It is made when its turn is first
    /// laid out: a session has thousands of texts, the panel shows a few.
    fn view(&mut self, names: Names, cx: &mut Context<AgentPanel>) -> Entity<MarkdownView> {
        if let Some(shown) = &mut self.shown {
            if shown.names != names {
                shown.names = names;
                shown.view.update(cx, |view, cx| view.set_names(names, cx));
            }
            return shown.view.clone();
        }
        let document = self.document.clone();
        let links = self.links.clone();
        let view = cx.new(|cx| MarkdownView::embedded(document, links, names, cx));
        let events = cx.subscribe(
            &view,
            |panel: &mut AgentPanel, view, event: &MarkdownEvent, cx| {
                panel.view_event(view, event, cx)
            },
        );
        self.shown = Some(Shown {
            view: view.clone(),
            names,
            _events: events,
        });
        view
    }
}

/// A part of a turn as the panel made it ready.
enum Part {
    /// A text of the agent.
    Answer(Box<Answer>),
    /// What the user typed: the lines that are shown, and how many are not.
    Typed { text: String, more: usize },
    /// A tool call: the name of the tool, and on what.
    Tool { name: String, on: String },
}

impl Part {
    fn new(from_user: bool, part: &PanelPart, remote: Option<&str>) -> Self {
        match part {
            // The name comes from a session file: it is shown as data. On
            // what the tool was called comes as the agent wrote it, and is
            // made one line here by the rule for the text of a command: a
            // line break is a sign that shows, nothing in it is hidden.
            PanelPart::Tool { name, on } => Part::Tool {
                name: as_data(name),
                on: shown_on_one_line(on),
            },
            // What the user typed is literal: nothing in it is formatting.
            PanelPart::Text(text) if from_user => {
                let (text, more) = typed(text);
                Part::Typed { text, more }
            }
            PanelPart::Text(text) => Part::Answer(Box::new(Answer::new(text, remote))),
        }
    }
}

/// A turn as the panel made it ready.
struct Turn {
    parts: Vec<Part>,
    /// How many links, code blocks and tool calls it has.
    counts: Counts,
    /// The numbers of its first ones among all of the session.
    first: Counts,
    /// Whether the list has built it since the content was set.
    built: bool,
}

impl Turn {
    fn new(turn: &PanelTurn, remote: Option<&str>) -> Self {
        let parts = turn
            .parts
            .iter()
            .map(|part| Part::new(turn.from_user, part, remote))
            .collect();
        Self::of(parts)
    }

    fn of(parts: Vec<Part>) -> Self {
        let mut counts = Counts::default();
        for part in &parts {
            match part {
                Part::Answer(answer) => {
                    counts.links += answer.links.len();
                    counts.codes += answer.codes;
                }
                Part::Tool { .. } => counts.tools += 1,
                Part::Typed { .. } => {}
            }
        }
        Self {
            parts,
            counts,
            first: Counts::default(),
            built: false,
        }
    }

    /// The turn after its content changed. A turn usually changes by
    /// getting longer: the parts it had stay as they are, with their views
    /// and a selection in them.
    fn grown(self, before: &PanelTurn, now: &PanelTurn, remote: Option<&str>) -> Self {
        if before.from_user != now.from_user {
            return Self::new(now, remote);
        }
        let kept = before
            .parts
            .iter()
            .zip(&now.parts)
            .take_while(|(before, now)| before == now)
            .count();
        let mut parts = self.parts;
        parts.truncate(kept);
        parts.extend(
            now.parts[kept..]
                .iter()
                .map(|part| Part::new(now.from_user, part, remote)),
        );
        Self::of(parts)
    }

    /// Where the keyboard can be in the turn, in reading order: the part,
    /// and the place among the stops of that part.
    fn stops(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.parts.iter().enumerate().flat_map(|(part, state)| {
            let count = match state {
                Part::Answer(answer) => answer.stops.len(),
                Part::Typed { .. } | Part::Tool { .. } => 0,
            };
            (0..count).map(move |stop| (part, stop))
        })
    }
}

/// Where the keyboard is while the panel has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cursor {
    /// On the action in the band that takes the panel away.
    Close,
    /// On a link or a copy action: the turn, the part of the turn, and the
    /// place among the stops of that part.
    Stop {
        turn: usize,
        part: usize,
        stop: usize,
    },
}

/// The link the pointer is on.
struct Pointed {
    view: WeakEntity<MarkdownView>,
    url: String,
    /// Whether the words of the link name another address.
    differs: bool,
}

/// The panel at the right of the panes. See the module documentation.
pub struct AgentPanel {
    content: Option<PanelContent>,
    /// What the panel made of each turn, as many as the content has.
    turns: Vec<Turn>,
    /// Which turns are in view, and how far the list is scrolled.
    list: ListState,
    cursor: Cursor,
    /// Whether the place of the cursor is to be brought into view with the
    /// next frame.
    reveal: bool,
    /// Whether the panel had the keyboard when it was last built.
    had_keyboard: bool,
    pointed: Option<Pointed>,
    /// The view the last press went into: the one that may hold a
    /// selection.
    pressed: Option<WeakEntity<MarkdownView>>,
    /// Whether the list did not show its end when it was last laid out:
    /// the user reads further up. The marker under the list is there for
    /// as long. It is what the last frame found, not what a key or the
    /// wheel has just asked for: the list only knows where it ends up once
    /// it is laid out, and the marker must not come and go in between.
    away: bool,
    /// Whether something arrived while the user was reading further up.
    newer: bool,
    /// Whether the fixed line says that the answer was copied.
    answer_copied: bool,
    /// Takes `answer_copied` back after [`SAID_FOR`].
    said_reset: Option<Task<()>>,
    focus_handle: FocusHandle,
    /// The rem size the turns were last measured at. The list keeps the
    /// height of every turn it has measured; another text size makes them
    /// all wrong at once.
    measured_at: Option<Pixels>,
    /// The Git remote of the pane whose agent the panel shows, as the owner
    /// told it (`set_remote`). References are links only with it.
    remote: Option<String>,
    /// How many subagents the agent runs and what it waits for, as the
    /// owner told it (`set_manager`).
    manager: Manager,
    /// What the hooks told the agent does, as the core's last round said;
    /// it comes before the state the session file gave.
    told: Option<PanelState>,
    /// The core could not tell what runs in the pane, as the owner told it
    /// (`set_untold`): without an agent to show, the panel says that and
    /// not that no agent runs there.
    untold: bool,
}

impl EventEmitter<AgentPanelEvent> for AgentPanel {}

impl AgentPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let list = ListState::new(0, ListAlignment::Top, px(OVERDRAW));
        list.set_follow_mode(FollowMode::Tail);
        let panel = cx.weak_entity();
        list.set_scroll_handler(move |_, _, cx| {
            // The list is in the middle of its own change here. The panel
            // only notes that what was under the pointer has moved.
            let _ = panel.update(cx, |panel, cx| panel.scrolled(cx));
        });
        Self {
            content: None,
            turns: Vec::new(),
            list,
            cursor: Cursor::Close,
            reveal: false,
            had_keyboard: false,
            pointed: None,
            pressed: None,
            away: false,
            newer: false,
            answer_copied: false,
            said_reset: None,
            focus_handle: cx.focus_handle(),
            measured_at: None,
            remote: None,
            manager: Manager::default(),
            told: None,
            untold: false,
        }
    }

    /// How many subagents the agent the panel shows runs and what it waits
    /// for, as the core said in its last round; the default for none and
    /// for nothing. The head of the panel says it in words.
    pub fn set_manager(&mut self, manager: Manager, cx: &mut Context<Self>) {
        if self.manager == manager {
            return;
        }
        self.manager = manager;
        cx.notify();
    }

    /// What the hooks of the agent the panel shows told it does, as the
    /// core said in its last round; `None` where no hook has told anything.
    /// The head takes it before the state of the session file: over SSH the
    /// file may say nothing known while the hooks say the agent waits.
    pub fn set_told(&mut self, told: Option<PanelState>, cx: &mut Context<Self>) {
        if self.told == told {
            return;
        }
        self.told = told;
        cx.notify();
    }

    /// The state the head shows, if the panel shows an agent: what the
    /// hooks told, else what the session file says, then what the manager
    /// waits for ([`shown_state`]).
    pub fn shown_state(&self) -> Option<PanelState> {
        self.content
            .as_ref()
            .map(|content| shown_state(self.told.unwrap_or(content.state), self.manager))
    }

    /// Whether the core could not tell what runs in the pane whose agent
    /// the panel is for (a pane on a host whose shell Mimir cannot find, a
    /// pane whose program has ended, a host that is not connected). While
    /// there is no agent to show, the panel then says that Mimir cannot
    /// tell, rather than that no agent runs there.
    pub fn set_untold(&mut self, untold: bool, cx: &mut Context<Self>) {
        if self.untold == untold {
            return;
        }
        self.untold = untold;
        cx.notify();
    }

    /// What the owner told last of whether the core could tell what runs
    /// in the pane.
    pub fn untold(&self) -> bool {
        self.untold
    }

    /// What the owner told last of the subagents and of what the agent
    /// waits for.
    pub fn manager(&self) -> Manager {
        self.manager
    }

    /// The Git remote of the directory of the pane whose agent the panel
    /// shows, as an address on the web without a user or a password, or
    /// `None`. References in the answers lead to addresses made from it.
    /// Where it changes, the answers are read again with it: the links and
    /// the places of the keyboard are others then.
    pub fn set_remote(&mut self, remote: Option<String>, cx: &mut Context<Self>) {
        if self.remote == remote {
            return;
        }
        self.remote = remote;
        let Some(content) = &self.content else {
            return;
        };
        let remote = self.remote.as_deref();
        self.turns = content
            .turns
            .iter()
            .map(|turn| Turn::new(turn, remote))
            .collect();
        self.list.remeasure();
        self.renumber(0);
        // What the keyboard or the pointer was on may be another link now:
        // the keyboard goes back to where a stray Enter opens nothing.
        self.cursor = Cursor::Close;
        self.forget_pointer(cx);
        self.pressed = None;
        cx.notify();
    }

    /// The remote the owner told last.
    pub fn remote(&self) -> Option<&str> {
        self.remote.as_deref()
    }

    /// `None`: the active pane has no agent Mimir knows of.
    ///
    /// What is there and has not changed stays as it is: the place the user
    /// scrolled to, a selection, the keyboard. The panel takes content as
    /// that of another session, and starts at its end, when the agent, the
    /// place or the first turn is another one. An owner that hands over
    /// only the last turns of a long session must therefore not let that
    /// window slide with every turn.
    pub fn set_content(&mut self, content: Option<PanelContent>, cx: &mut Context<Self>) {
        if self.content == content {
            return;
        }
        let old = self.content.take();
        let remote = self.remote.clone();
        let remote = remote.as_deref();
        let Some(new) = content else {
            self.turns.clear();
            self.list.reset(0);
            self.start_anew(cx);
            cx.notify();
            return;
        };
        let old_turns: &[PanelTurn] = match &old {
            Some(old) => old.turns.as_slice(),
            None => &[],
        };
        let same = old_turns
            .iter()
            .zip(&new.turns)
            .take_while(|(old, new)| old == new)
            .count();
        let another = match &old {
            None => true,
            Some(old) => {
                old.agent != new.agent
                    || old.place != new.place
                    || (same == 0 && !old.turns.is_empty())
            }
        };
        if another {
            self.turns = new
                .turns
                .iter()
                .map(|turn| Turn::new(turn, remote))
                .collect();
            self.list.reset(new.turns.len());
            self.list.set_follow_mode(FollowMode::Tail);
            self.start_anew(cx);
            self.renumber(0);
        } else {
            let (old_len, new_len) = (old_turns.len(), new.turns.len());
            let common = old_len.min(new_len);
            // What the keyboard was on is no longer what it was: it goes
            // back to where a stray Enter opens nothing.
            if matches!(self.cursor, Cursor::Stop { turn, .. } if turn >= same) {
                self.cursor = Cursor::Close;
            }
            let mut changed = self.turns.split_off(same.min(self.turns.len())).into_iter();
            for (index, turn) in new.turns.iter().enumerate().skip(same) {
                let state = match (changed.next(), old_turns.get(index)) {
                    (Some(state), Some(before)) => state.grown(before, turn, remote),
                    _ => Turn::new(turn, remote),
                };
                self.turns.push(state);
            }
            // A turn that changed is measured again where it stands; the
            // place the user scrolled to stays. Turns that came or went are
            // at the end.
            if same < common {
                self.list.remeasure_items(same..common);
            }
            if old_len != new_len {
                self.list.splice(common..old_len, new_len - common);
            }
            self.renumber(same);
            // A link the pointer was on may be gone with its view.
            if self
                .pointed
                .as_ref()
                .is_some_and(|pointed| !self.shows(&pointed.view))
            {
                self.pointed = None;
            }
            let turns_changed = same < old_len.max(new_len);
            if turns_changed && self.away {
                self.newer = true;
            }
        }
        self.content = Some(new);
        cx.notify();
    }

    pub fn content(&self) -> Option<&PanelContent> {
        self.content.as_ref()
    }

    /// The address the fixed line shows: where the link leads that the
    /// pointer is on, or else the one the keyboard is on.
    pub fn target(&self) -> Option<&str> {
        match &self.pointed {
            Some(pointed) => Some(pointed.url.as_str()),
            None => self.cursor_link().map(|(url, _)| url),
        }
    }

    /// Whether the fixed line says that the words of the link it shows
    /// name another address than the link leads to.
    pub fn target_differs(&self) -> bool {
        match &self.pointed {
            Some(pointed) => pointed.differs,
            None => self.cursor_link().is_some_and(|(_, differs)| differs),
        }
    }

    /// Whether new content keeps the end of the list in view: the list
    /// shows its end, and the user has not scrolled away from it.
    pub fn follows_newest(&self) -> bool {
        self.list.is_following_tail()
    }

    /// Whether something arrived while the user was reading further up, as
    /// the marker under the list says.
    pub fn has_newer(&self) -> bool {
        self.newer && self.away
    }

    /// Where every link of the session leads, in reading order: the number
    /// of a link in its name for tests is its place here.
    pub fn links(&self) -> Vec<String> {
        self.answers()
            .flat_map(|answer| answer.links.iter().map(|link| link.url.clone()))
            .collect()
    }

    /// The last answer of the agent as text, the way the key copies it:
    /// what the newest turn of the agent says, without its tool calls.
    pub fn last_answer(&self) -> Option<String> {
        self.turns.iter().rev().find_map(|turn| {
            let texts: Vec<String> = turn
                .parts
                .iter()
                .filter_map(|part| match part {
                    Part::Answer(answer) => Some(answer.document.text()),
                    Part::Typed { .. } | Part::Tool { .. } => None,
                })
                .filter(|text| !text.is_empty())
                .collect();
            (!texts.is_empty()).then(|| texts.join("\n\n"))
        })
    }

    /// Whether the fixed line says that the answer was copied.
    pub fn says_copied(&self) -> bool {
        self.answer_copied
    }

    /// The code block whose action says that it was copied: its number in
    /// the session.
    pub fn copied_code(&self, cx: &App) -> Option<usize> {
        for turn in &self.turns {
            let mut first = turn.first.codes;
            for part in &turn.parts {
                let Part::Answer(answer) = part else {
                    continue;
                };
                let copied = answer
                    .shown
                    .as_ref()
                    .and_then(|shown| shown.view.read(cx).copied_block());
                if let Some(block) = copied {
                    let before = answer
                        .document
                        .blocks()
                        .iter()
                        .take(block)
                        .filter(|block| matches!(block.kind, BlockKind::Code { .. }))
                        .count();
                    return Some(first + before);
                }
                first += answer.codes;
            }
        }
        None
    }

    /// How many turns the list has built since the content was set: the
    /// ones in view and a little around them, whatever the session holds.
    pub fn turns_built(&self) -> usize {
        self.turns.iter().filter(|turn| turn.built).count()
    }

    /// The view that shows a text of the agent, once its turn was laid
    /// out: for whoever wants to know where a character of it stands.
    pub fn answer_view(&self, turn: usize, part: usize) -> Option<Entity<MarkdownView>> {
        match self.turns.get(turn)?.parts.get(part)? {
            Part::Answer(answer) => answer.shown.as_ref().map(|shown| shown.view.clone()),
            Part::Typed { .. } | Part::Tool { .. } => None,
        }
    }

    /// The texts of the agent, in reading order.
    fn answers(&self) -> impl Iterator<Item = &Answer> + '_ {
        self.turns
            .iter()
            .flat_map(|turn| turn.parts.iter())
            .filter_map(|part| match part {
                Part::Answer(answer) => Some(&**answer),
                Part::Typed { .. } | Part::Tool { .. } => None,
            })
    }

    /// Whether a view is one of those the panel shows.
    fn shows(&self, view: &WeakEntity<MarkdownView>) -> bool {
        self.answers().any(|answer| {
            answer
                .shown
                .as_ref()
                .is_some_and(|shown| shown.view == *view)
        })
    }

    /// The link the keyboard is on, and whether its words name another
    /// address: only while the panel has the keyboard.
    fn cursor_link(&self) -> Option<(&str, bool)> {
        let Cursor::Stop { turn, part, stop } = self.cursor else {
            return None;
        };
        if !self.had_keyboard {
            return None;
        }
        let Part::Answer(answer) = self.turns.get(turn)?.parts.get(part)? else {
            return None;
        };
        match answer.stops.get(stop)? {
            MarkdownStop::Link(link) => {
                let url = answer.links.get(*link)?.url.as_str();
                let differs = answer.differs.get(*link).copied().unwrap_or(false);
                Some((url, differs))
            }
            MarkdownStop::Copy(_) => None,
        }
    }

    /// Gives every turn from `from` on the numbers of its first link, code
    /// block and tool call.
    fn renumber(&mut self, from: usize) {
        let mut first = match from
            .checked_sub(1)
            .and_then(|before| self.turns.get(before))
        {
            Some(before) => before.first.plus(before.counts),
            None => Counts::default(),
        };
        for turn in self.turns.iter_mut().skip(from) {
            turn.first = first;
            first = first.plus(turn.counts);
        }
    }

    /// Forgets what belonged to the content that was shown before.
    fn start_anew(&mut self, cx: &mut Context<Self>) {
        self.cursor = Cursor::Close;
        self.reveal = false;
        self.forget_pointer(cx);
        self.pressed = None;
        self.away = false;
        self.newer = false;
    }

    /// The pointer is on no link until it moves again: what was under it
    /// has moved, or the keyboard has taken over.
    fn forget_pointer(&mut self, cx: &mut Context<Self>) {
        if let Some(pointed) = self.pointed.take() {
            if let Some(view) = pointed.view.upgrade() {
                view.update(cx, |view, _| view.pointer_left());
            }
        }
    }

    /// The list was scrolled by the user.
    fn scrolled(&mut self, cx: &mut Context<Self>) {
        self.forget_pointer(cx);
        cx.notify();
    }

    /// Runs after a frame in which the list left its end or came back to
    /// it: the marker under it comes or goes.
    fn follow_changed(&mut self, cx: &mut Context<Self>) {
        self.away = !self.list.is_following_tail();
        if !self.away {
            self.newer = false;
        }
        cx.notify();
    }

    /// Whether the list, now that it is laid out, shows its end or not
    /// otherwise than the panel knows.
    fn follow_differs(&self) -> bool {
        self.list.is_following_tail() == self.away
    }

    fn view_event(
        &mut self,
        view: Entity<MarkdownView>,
        event: &MarkdownEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            MarkdownEvent::LinkChosen(url) => self.choose(url, cx),
            MarkdownEvent::LinkPointed(Some(url)) => {
                let differs = self.answers().any(|answer| {
                    answer
                        .shown
                        .as_ref()
                        .is_some_and(|shown| shown.view == view)
                        && answer
                            .links
                            .iter()
                            .zip(&answer.differs)
                            .any(|(link, differs)| link.url == *url && *differs)
                });
                self.pointed = Some(Pointed {
                    view: view.downgrade(),
                    url: url.clone(),
                    differs,
                });
                cx.notify();
            }
            MarkdownEvent::LinkPointed(None) => {
                if self
                    .pointed
                    .as_ref()
                    .is_some_and(|pointed| pointed.view == view)
                {
                    self.pointed = None;
                    cx.notify();
                }
            }
            // One selection in the panel: a press into another text takes
            // back the one before.
            MarkdownEvent::Pressed => {
                let earlier = self.pressed.replace(view.downgrade());
                if let Some(earlier) = earlier.and_then(|earlier| earlier.upgrade()) {
                    if earlier != view {
                        earlier.update(cx, |earlier, cx| earlier.clear_selection(cx));
                    }
                }
            }
        }
    }

    /// Tells the owner about a link that was chosen. The address is judged
    /// here once more, whatever was shown as a link.
    fn choose(&mut self, url: &str, cx: &mut Context<Self>) {
        if is_web_link(url) {
            cx.emit(AgentPanelEvent::LinkChosen(url.to_owned()));
        }
    }

    /// The first link or copy action in the turns from `from` on.
    fn stop_from(&self, from: usize) -> Option<Cursor> {
        self.turns
            .iter()
            .enumerate()
            .skip(from)
            .find_map(|(turn, state)| {
                let (part, stop) = state.stops().next()?;
                Some(Cursor::Stop { turn, part, stop })
            })
    }

    /// The last link or copy action in the turns before `before`.
    fn stop_before_turn(&self, before: usize) -> Option<Cursor> {
        self.turns
            .iter()
            .enumerate()
            .take(before)
            .rev()
            .find_map(|(turn, state)| {
                let (part, stop) = state.stops().last()?;
                Some(Cursor::Stop { turn, part, stop })
            })
    }

    /// Tab and Shift+Tab. From the action in the band Tab goes to the
    /// first link or copy action of what is in view, and on from there in
    /// the order of reading; behind the last one it is back in the band.
    /// Shift+Tab goes the other way.
    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let next = match (self.cursor, forward) {
            (Cursor::Close, true) => {
                // Where what is in view and everything below it has none,
                // the nearest one above: the keyboard stays close to what
                // the user reads.
                let in_view = self.list.logical_scroll_top().item_ix;
                self.stop_from(in_view)
                    .or_else(|| self.stop_before_turn(in_view))
            }
            (Cursor::Close, false) => self.stop_before_turn(self.turns.len()),
            (Cursor::Stop { turn, part, stop }, true) => self
                .turns
                .get(turn)
                .and_then(|state| {
                    state
                        .stops()
                        .skip_while(|at| *at != (part, stop))
                        .nth(1)
                        .map(|(part, stop)| Cursor::Stop { turn, part, stop })
                })
                .or_else(|| self.stop_from(turn + 1)),
            (Cursor::Stop { turn, part, stop }, false) => self
                .turns
                .get(turn)
                .and_then(|state| {
                    state
                        .stops()
                        .take_while(|at| *at != (part, stop))
                        .last()
                        .map(|(part, stop)| Cursor::Stop { turn, part, stop })
                })
                .or_else(|| self.stop_before_turn(turn)),
        };
        self.move_cursor(next.unwrap_or(Cursor::Close), cx);
    }

    /// Puts the keyboard somewhere and brings that into view.
    fn move_cursor(&mut self, to: Cursor, cx: &mut Context<Self>) {
        self.cursor = to;
        // The pointer has not moved: from here on the fixed line shows
        // where the keyboard is.
        self.forget_pointer(cx);
        if let Cursor::Stop { turn, .. } = to {
            // Nothing may pull the list to its end while the keyboard walks
            // it. Where it still shows its end it follows again by itself.
            self.list.pause_following_tail();
            let in_view = self.list.item_is_above_viewport(turn) == Some(false)
                && self.list.item_is_below_viewport(turn) == Some(false);
            if !in_view {
                self.list.scroll_to(ListOffset {
                    item_ix: turn,
                    offset_in_item: px(0.),
                });
            }
            // The view of the turn does the rest once it is laid out.
            self.reveal = true;
        }
        cx.notify();
    }

    /// Enter on a link or a copy action.
    fn press_stop(&mut self, turn: usize, part: usize, stop: usize, cx: &mut Context<Self>) {
        let Some(Part::Answer(answer)) = self.turns.get(turn).and_then(|turn| turn.parts.get(part))
        else {
            return;
        };
        let Some(stop) = answer.stops.get(stop).copied() else {
            return;
        };
        match stop {
            MarkdownStop::Link(link) => {
                let Some(url) = answer.links.get(link).map(|link| link.url.clone()) else {
                    return;
                };
                if self.target() == Some(url.as_str()) {
                    self.choose(&url, cx);
                } else {
                    // The fixed line shows another link, the one under the
                    // pointer. The keyboard opens only what that line
                    // shows: this press makes it show its own link.
                    self.forget_pointer(cx);
                    cx.notify();
                }
            }
            MarkdownStop::Copy(block) => match &answer.shown {
                Some(shown) => shown.view.update(cx, |view, cx| view.copy_block(block, cx)),
                // Its turn is not in view. The code is the same.
                None => {
                    if let Some(code) = answer.document.blocks().get(block) {
                        cx.write_to_clipboard(ClipboardItem::new_string(code.text.clone()));
                    }
                }
            },
        }
    }

    /// Goes to the newest answer and stays with it.
    fn go_to_newest(&mut self, cx: &mut Context<Self>) {
        self.list.set_follow_mode(FollowMode::Tail);
        self.away = false;
        self.newer = false;
        self.forget_pointer(cx);
        cx.notify();
    }

    /// Scrolls the list down by this much, or up if it is negative.
    fn scroll_by(&mut self, down: f32, cx: &mut Context<Self>) {
        self.list.scroll_by(px(down));
        self.forget_pointer(cx);
        cx.notify();
    }

    /// What Page Up and Page Down scroll by: what the list shows, less two
    /// lines that stay in view to read on from.
    fn page_step(&self, window: &Window) -> f32 {
        let room = f32::from(self.list.viewport_bounds().size.height);
        let line = TEXT_LINE * theme::scale(window);
        (room - 2. * line).max(line)
    }

    fn close(&mut self, _: &Close, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(AgentPanelEvent::Closed);
    }

    fn focus_next(&mut self, _: &FocusNext, _window: &mut Window, cx: &mut Context<Self>) {
        self.step(true, cx);
    }

    fn focus_previous(&mut self, _: &FocusPrevious, _window: &mut Window, cx: &mut Context<Self>) {
        self.step(false, cx);
    }

    fn press(&mut self, _: &Press, _window: &mut Window, cx: &mut Context<Self>) {
        match self.cursor {
            Cursor::Close => cx.emit(AgentPanelEvent::Closed),
            Cursor::Stop { turn, part, stop } => self.press_stop(turn, part, stop, cx),
        }
    }

    fn jump_to_newest(&mut self, _: &ToNewest, _window: &mut Window, cx: &mut Context<Self>) {
        self.go_to_newest(cx);
    }

    fn jump_to_oldest(&mut self, _: &ToOldest, _window: &mut Window, cx: &mut Context<Self>) {
        self.list.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
        self.forget_pointer(cx);
        cx.notify();
    }

    fn scroll_up(&mut self, _: &ScrollUp, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(-SCROLL_STEP * theme::scale(window), cx);
    }

    fn scroll_down(&mut self, _: &ScrollDown, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(SCROLL_STEP * theme::scale(window), cx);
    }

    fn page_up(&mut self, _: &PageUp, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(-self.page_step(window), cx);
    }

    fn page_down(&mut self, _: &PageDown, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll_by(self.page_step(window), cx);
    }

    fn copy_selection(&mut self, _: &CopySelection, _window: &mut Window, cx: &mut Context<Self>) {
        // The view the last press went into is the one with the selection.
        let Some(view) = self.pressed.as_ref().and_then(|view| view.upgrade()) else {
            return;
        };
        let text = view.read(cx).selected_text();
        if let Some(text) = text.filter(|text| !text.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn copy_answer(&mut self, _: &CopyAnswer, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.last_answer() else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.answer_copied = true;
        // A task that is replaced is cancelled: the moment starts anew.
        self.said_reset = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAID_FOR).await;
            let _ = this.update(cx, |this, cx| {
                this.answer_copied = false;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// One turn, built when the list asks for it: its head, and under it
    /// its parts in the order the agent made them.
    fn turn_element(
        &mut self,
        index: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (Some(content), Some(state)) = (&self.content, self.turns.get_mut(index)) else {
            return div().into_any_element();
        };
        let Some(turn) = content.turns.get(index) else {
            return div().into_any_element();
        };
        state.built = true;

        let who = if turn.from_user {
            t!("agent_panel.you").into_owned()
        } else {
            as_data(&content.agent)
        };
        let before = index
            .checked_sub(1)
            .and_then(|before| content.turns.get(before))
            .and_then(|before| before.time_ms);
        let time = turn.time_ms.map(|time| turn_time(time, before));

        let cursor = match self.cursor {
            Cursor::Stop { turn, part, stop } if turn == index && self.had_keyboard => {
                Some((part, stop))
            }
            _ => None,
        };
        let mut number = state.first;
        let mut parts: Vec<AnyElement> = Vec::with_capacity(state.parts.len());
        for (place, part) in state.parts.iter_mut().enumerate() {
            match part {
                Part::Answer(answer) => {
                    let names = Names {
                        link: LINK_NAME,
                        code: CODE_NAME,
                        copy: COPY_NAME,
                        first_link: number.links,
                        first_code: number.codes,
                    };
                    let wanted = cursor
                        .filter(|(part, _)| *part == place)
                        .and_then(|(_, stop)| answer.stops.get(stop).copied());
                    let reveal = wanted.is_some() && std::mem::take(&mut self.reveal);
                    let view = answer.view(names, cx);
                    if reveal || view.read(cx).cursor() != wanted {
                        view.update(cx, |view, cx| view.set_cursor(wanted, reveal, cx));
                    }
                    number.links += answer.links.len();
                    number.codes += answer.codes;
                    parts.push(view.into_any_element());
                    if answer.cut > 0 {
                        parts.push(cut_note(answer.cut).into_any_element());
                    }
                }
                Part::Typed { text, more } => {
                    parts.push(typed_lines(index, text.clone(), *more).into_any_element());
                }
                Part::Tool { name, on } => {
                    let line = tool_line(number.tools, name.clone(), on.clone());
                    parts.push(line.into_any_element());
                    number.tools += 1;
                }
            }
        }

        div()
            .debug_selector(move || format!("agent-panel-turn-{index}"))
            // The list lays every turn out on its own; the turn takes the
            // width of the list.
            .w_full()
            .px(m(PAD))
            .pb(m(PAD))
            .flex()
            .flex_col()
            .gap(m(PAD_SMALL))
            .child(turn_head(who, turn.from_user, time))
            .children(parts)
            .into_any_element()
    }

    /// The band: which agent, and the way out. The action has its frame in
    /// the colour of text where the keyboard is.
    fn band(&self, title: String, focused: bool, cx: &Context<Self>) -> Div {
        let close = div()
            .id("agent-panel-close")
            .debug_selector(|| "agent-panel-close".into())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, event: &MouseDownEvent, window, cx| {
                    // Where the keyboard goes from here is up to the owner.
                    window.prevent_default();
                    cx.stop_propagation();
                    // The second click of a double click is no second wish.
                    if event.click_count <= 1 {
                        cx.emit(AgentPanelEvent::Closed);
                    }
                }),
            );
        let on_close = focused && self.cursor == Cursor::Close;
        let close = page::button_look(close, Tone::Plain, on_close)
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .child(t!("agent_panel.close").into_owned());
        // The way to the record of what the agent did, beside the way out.
        let record = div()
            .id("agent-panel-record")
            .debug_selector(|| "agent-panel-record".into())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if event.click_count <= 1 {
                        cx.emit(AgentPanelEvent::RecordRequested);
                    }
                }),
            );
        let record = page::button_look(record, Tone::Plain, false)
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .child(t!("agent_panel.record").into_owned());
        page::band()
            .child(page::band_label(title).debug_selector(|| "agent-panel-agent".into()))
            .child(record)
            .child(close)
    }

    /// The marker under the list while it does not show its end: it leads
    /// there, and says when something new has arrived. It is filled then,
    /// because going there is the next step.
    fn newer_marker(&self, cx: &Context<Self>) -> Div {
        let (label, tone) = if self.newer {
            (t!("agent_panel.newer_arrived").into_owned(), Tone::Primary)
        } else {
            (t!("agent_panel.to_newest").into_owned(), Tone::Plain)
        };
        let marker = div()
            .id("agent-panel-newer")
            .debug_selector(|| "agent-panel-newer".into())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if event.click_count <= 1 {
                        this.go_to_newest(cx);
                    }
                }),
            );
        let marker = page::button_look(marker, tone, false)
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .child(label);
        div()
            .flex_none()
            .w_full()
            .px(m(PAD))
            .py(m(PAD_SMALL))
            .flex()
            .items_center()
            .justify_end()
            .gap(m(PAD))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(marker)
            // The key that does the same.
            .child(page::keys(&shortcuts::display("end")))
    }

    /// The fixed line at the foot: where a link leads, or that the answer
    /// was copied, or what the line is for. It lies over the room that is
    /// kept free for it and grows upwards, over the list, for an address
    /// that needs more than one line: nothing in the list moves when the
    /// pointer comes onto a link.
    fn foot(&self) -> Div {
        let line = match self.target() {
            // The address has passed `is_web_link`: nothing in it hides.
            // It is never cut short.
            Some(target) => {
                let differs = self.target_differs().then(|| {
                    div()
                        .debug_selector(|| "agent-panel-target-differs".into())
                        .text_color(rgb(TEXT_MUTED))
                        .child(t!("agent_panel.target_differs").into_owned())
                });
                div().flex().flex_col().children(differs).child(
                    div()
                        .debug_selector(|| "agent-panel-target".into())
                        .text_color(rgb(TEXT))
                        .child(target.to_owned()),
                )
            }
            None if self.answer_copied => div()
                .debug_selector(|| "agent-panel-said".into())
                .text_color(rgb(TEXT))
                .child(t!("agent_panel.answer_copied").into_owned()),
            None => div()
                .debug_selector(|| "agent-panel-hint".into())
                .truncate()
                .text_color(rgb(TEXT_FAINT))
                .child(t!("agent_panel.target_hint").into_owned()),
        };
        div()
            .debug_selector(|| "agent-panel-foot".into())
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .min_h(m(FOOT_HEIGHT))
            .px(m(PAD))
            .py(m(ROW_INSET))
            .bg(rgb(SURFACE))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(line)
    }
}

/// What the agent does and where, under the band. While it waits for the
/// user the state is a lit tile, and the row behind it is the surface of
/// that lamp across the panel: the one thing in the panel that has a
/// colour, and only then.
fn state_strip(content: &PanelContent, told: Option<PanelState>, manager: Manager) -> Div {
    let shown = shown_state(told.unwrap_or(content.state), manager);
    let waiting = shown == PanelState::Waiting;
    let words = format!("{} {}", state_mark(shown), state_words(shown));
    let state = div()
        .debug_selector(|| "agent-panel-state".into())
        .flex_none()
        .whitespace_nowrap()
        .child(words);
    let state = match shown {
        PanelState::Waiting => state
            .px(m(PAD_SMALL))
            .rounded(m(RADIUS))
            .bg(rgb(WAITING))
            .text_color(rgb(ON_LAMP))
            .font_weight(FontWeight::BOLD),
        PanelState::Working => state.text_color(rgb(TEXT_MUTED)),
        PanelState::Done => state.text_color(rgb(TEXT)),
        PanelState::Unknown => state.text_color(rgb(TEXT_FAINT)),
    };
    // The place comes from the owner, who made it from a host's words: it
    // is shown as data, on as many lines as it takes.
    let place = as_data(&content.place);
    let place = (!place.is_empty()).then(|| {
        div()
            .debug_selector(|| "agent-panel-place".into())
            .min_w_0()
            .text_color(rgb(if waiting { TEXT } else { TEXT_MUTED }))
            .child(place)
    });
    // How many subagents run and what the agent waits for: beside the
    // state, in the same quiet voice as the place.
    let manager = manager.words().map(|words| {
        div()
            .debug_selector(|| "agent-panel-manager".into())
            .flex_none()
            .whitespace_nowrap()
            .text_color(rgb(if waiting { TEXT } else { TEXT_MUTED }))
            .child(words)
    });
    div()
        .debug_selector(|| "agent-panel-strip".into())
        .flex_none()
        .w_full()
        .min_h(m(ROW_HEIGHT))
        .px(m(PAD))
        .py(m(ROW_INSET))
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(m(PAD))
        .border_b_1()
        .border_color(rgb(LINE))
        .when(waiting, |strip| strip.bg(rgb(WAITING_SURFACE)))
        .child(state)
        .children(manager)
        .children(place)
}

/// A sentence that stands where the turns would: in the typeface of prose.
fn said(selector: &'static str, text: String) -> Div {
    page::note(text)
        .debug_selector(move || selector.into())
        .px(m(PAD))
        .py(m(PAD))
}

/// The start of a turn: who speaks, on a rule that runs to the time. What
/// the user said is quieter than what the agent said.
fn turn_head(who: String, from_user: bool, time: Option<String>) -> Div {
    let time = time.map(|time| {
        div()
            .flex_none()
            .whitespace_nowrap()
            .text_size(m(TEXT_SMALL))
            .text_color(rgb(TEXT_FAINT))
            .child(time)
    });
    div()
        .h(m(ROW_HEIGHT))
        .flex_none()
        .flex()
        .items_center()
        .gap(m(PAD))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(rgb(if from_user { TEXT_MUTED } else { TEXT }))
                .child(who),
        )
        .child(page::rule().flex_1())
        .children(time)
}

/// What the user typed: in the terminal's typeface behind a prompt sign,
/// as it stood in the terminal, and quieter than an answer.
fn typed_lines(turn: usize, text: String, more: usize) -> Div {
    let more = (more > 0).then(|| {
        div()
            .text_size(m(TEXT_SMALL))
            .text_color(rgb(TEXT_FAINT))
            .child(more_lines_text(more))
    });
    div()
        .flex_none()
        .flex()
        .items_start()
        .child(
            div()
                .debug_selector(move || format!("agent-panel-prompt-{turn}"))
                .w(m(INDENT))
                .flex_none()
                .text_color(rgb(TEXT_FAINT))
                .child(PROMPT_SIGN),
        )
        .child(
            div()
                .debug_selector(move || format!("agent-panel-typed-{turn}"))
                .flex_1()
                .min_w_0()
                .text_color(rgb(TEXT_MUTED))
                .child(text)
                .children(more),
        )
}

/// A tool call: one quiet line, whatever the call was about. What does not
/// fit is cut at the end of the line.
fn tool_line(number: usize, name: String, on: String) -> Div {
    div()
        .debug_selector(move || format!("agent-panel-tool-{number}"))
        .h(m(TEXT_LINE))
        .flex_none()
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(m(PAD))
        .text_size(m(TEXT_SMALL))
        .child(
            div()
                .flex_none()
                .max_w(m(TOOL_NAME_WIDTH))
                .truncate()
                .text_color(rgb(TEXT_MUTED))
                .child(name),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(rgb(TEXT_FAINT))
                .child(on),
        )
}

/// Says that the end of a text of the agent is not shown, and how much.
fn cut_note(bytes: usize) -> Div {
    div()
        .flex_none()
        .text_size(m(TEXT_SMALL))
        .text_color(rgb(TEXT_MUTED))
        .child(t!("agent_panel.text_cut", count = bytes).into_owned())
}

/// Sees, once the list is laid out, whether it shows its end. The list
/// only knows that then: it follows the newest again by itself where a
/// scroll or a key has brought it back to its end.
struct Watch {
    panel: Entity<AgentPanel>,
}

impl Element for Watch {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        // Takes no room in the panel.
        let style = Style {
            position: Position::Absolute,
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // This element stands behind the list, so the list is laid out.
        if self.panel.read(cx).follow_differs() {
            let panel = self.panel.clone();
            // Not now: this frame is drawn with what the panel knew. The
            // marker comes or goes with the next one.
            window.defer(cx, move |_, cx| {
                panel.update(cx, |panel, cx| panel.follow_changed(cx));
            });
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }
}

impl Focusable for AgentPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for AgentPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        if focused && !self.had_keyboard {
            // The keyboard arrives on the way out and on nothing else: a
            // stray Enter then closes the panel and opens nothing.
            self.cursor = Cursor::Close;
        }
        self.had_keyboard = focused;
        let rem_size = window.rem_size();
        if self
            .measured_at
            .is_some_and(|measured| measured != rem_size)
        {
            self.list.remeasure();
        }
        self.measured_at = Some(rem_size);

        let title = match &self.content {
            Some(content) => as_data(&content.agent),
            None => t!("agent_panel.title").into_owned(),
        };
        let band = self.band(title, focused, cx);
        // The band and the strip under it: which agent, what it does and
        // where. They are never scrolled away.
        let head = div()
            .debug_selector(|| "agent-panel-band".into())
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .child(band);
        // No background: see the module documentation. Whatever would
        // reach beyond the panel is cut off at its edge.
        let panel = div()
            .debug_selector(|| "agent-panel".into())
            .size_full()
            .relative()
            .overflow_hidden()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::close))
            .on_action(cx.listener(Self::focus_next))
            .on_action(cx.listener(Self::focus_previous))
            .on_action(cx.listener(Self::press))
            .on_action(cx.listener(Self::jump_to_newest))
            .on_action(cx.listener(Self::jump_to_oldest))
            .on_action(cx.listener(Self::scroll_up))
            .on_action(cx.listener(Self::scroll_down))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::copy_selection))
            .on_action(cx.listener(Self::copy_answer))
            // The hairline between the panes and the panel.
            .border_l_1()
            .border_color(rgb(LINE))
            .font_family(MONO_FONT)
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .text_color(rgb(TEXT_MUTED));

        let Some(content) = &self.content else {
            let empty = if self.untold {
                said(
                    "agent-panel-untold",
                    t!("agent_panel.cannot_tell").into_owned(),
                )
            } else {
                said("agent-panel-empty", t!("agent_panel.no_agent").into_owned())
            };
            return panel.child(head).child(empty);
        };

        let head = head.child(state_strip(content, self.told, self.manager));
        // Entries that could not be read are missing from the turns: that
        // says how complete the list is, so it stands above the list, as
        // bright as text that is read, and does not scroll away.
        let skipped = skipped_text(content.skipped).map(|text| {
            div()
                .debug_selector(|| "agent-panel-skipped".into())
                .flex_none()
                .w_full()
                .px(m(PAD))
                .py(m(ROW_INSET))
                .border_b_1()
                .border_color(rgb(LINE))
                .font_family(PROSE_FONT)
                .text_size(m(PROSE_SIZE))
                .line_height(m(PROSE_LINE))
                .text_color(rgb(TEXT))
                .child(text)
        });
        let turns = div()
            .debug_selector(|| "agent-panel-turns".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col();
        let turns = if content.turns.is_empty() {
            turns.child(said(
                "agent-panel-no-turns",
                t!("agent_panel.no_turns").into_owned(),
            ))
        } else {
            let build = cx.processor(
                |this: &mut Self, index: usize, window: &mut Window, cx: &mut Context<Self>| {
                    this.turn_element(index, window, cx)
                },
            );
            turns.child(list(self.list.clone(), build).flex_1().min_h_0().w_full())
        };
        let marker = (self.away && !content.turns.is_empty()).then(|| self.newer_marker(cx));

        panel
            .child(head)
            .children(skipped)
            .child(turns)
            .children(marker)
            .child(Watch { panel: cx.entity() })
            // The room of the fixed line, which lies over it.
            .child(div().h(m(FOOT_HEIGHT)).flex_none())
            .child(self.foot())
    }
}
