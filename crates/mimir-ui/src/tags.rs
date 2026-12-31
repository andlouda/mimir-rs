//! The small tags beside the name of a pane: which agent runs in it and
//! what it does, how many subagents it has started, whether the pane is
//! held in a tmux session, and in the header of a pane its host where the
//! header does not name it already, and last how loaded that host is.
//!
//! A tag is a quiet chip: the terminal's type, small and faint, inside a
//! hairline. Nothing is filled but the tag of an agent that waits for the
//! user, which is a lit amber tile like every other place where someone
//! waits. An agent that waits for its own subagents is at work and lights
//! nothing; one that is done is never told as waiting. The load of a host
//! above its threshold is amber too, but only its hairline and its words,
//! and bold, so that it says so without the colour and is never taken for
//! someone who waits.
//!
//! What a tag says comes from the core and the user: data. The words are
//! the interface's own (`locales/`), the host is a name from a profile.
//! Tags are what the user sees; no tool of the control interface returns
//! them.
//!
//! Where room is short, tags give way before the name and before the
//! buttons of a header: [`fitting`] keeps as many from the front as fit,
//! counted in cells of the terminal's type, so that no tag is ever cut in
//! half.

use gpui::{div, prelude::*, rgb, AnyElement, Context, Div, FontWeight, Window};
use mimir_proto::control::Level;
use mimir_proto::ssh::SshShell;
use mimir_proto::{
    AgentKind, AgentState, HostLoad, PaneAgent, PaneChecks, PermissionMode, WaitsFor,
};
use rust_i18n::t;

use crate::theme::{
    m, INDENT, LINE, ON_LAMP, PAD_SMALL, RADIUS, SURFACE_RAISED, TEXT_FAINT, TEXT_MUTED, TEXT_SIZE,
    TEXT_SMALL, WAITING,
};

/// How a tag looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagLook {
    /// Faint, in a hairline: most tags.
    Quiet,
    /// A lit amber tile: the agent waits for the user.
    Waits,
    /// The user lets simple AI commands run unasked in the pane
    /// (docs/SPEC.md, "Einfache Befehle ohne Frage, je Pane"): a hairline
    /// and words a step stronger than the quiet tags, no fill. It never
    /// gives way where the others do.
    Unasked,
    /// Amber words in an amber hairline, bold, without a fill: the host is
    /// loaded above its threshold ([`load_tag`]).
    Strained,
    /// Muted words in a dashed hairline: a seal keeps the pane from AI
    /// clients until the vault is open ([`withheld_tag`]) or the user has
    /// confirmed its entry ([`unchecked_tag`]). Dashed, so that it is never
    /// taken for the user's own isolation.
    Withheld,
}

/// One tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    pub text: String,
    pub look: TagLook,
}

impl Tag {
    fn quiet(text: String) -> Self {
        Self {
            text,
            look: TagLook::Quiet,
        }
    }
}

/// The tag of a pane, a row or a profile of a server for maintenance
/// (`docs/SPEC.md`, "Wofür ein Profil ist"): quiet, for it is no state that
/// waits for the user. It stands first and never gives way: where room is
/// short the name is cut before it, so that a pane for maintenance is
/// always known as one.
pub fn server_tag() -> Tag {
    steadfast("tag.server", TagLook::Quiet)
}

/// The tag of a profile in the list of the page SSH that has no kind yet
/// (one from before the kinds, or taken over from the old Mimir): quiet,
/// for it behaves as before and waits for nothing.
pub fn no_kind_tag() -> Tag {
    Tag::quiet(t!("tag.no_kind").into_owned())
}

/// Whether a tag is the one of a server ([`server_tag`]).
pub fn is_server(tag: &Tag) -> bool {
    *tag == server_tag()
}

/// The word of an open pane while no command runs there unasked
/// (`docs/SPEC.md`, "Zwei Arten von Panes: offen und geschlossen"): an AI
/// client the user lets in asks there. Quiet; the same word is strong where
/// commands run unasked ([`auto_mode_tag`]).
pub fn open_tag() -> Tag {
    steadfast("tag.open", TagLook::Quiet)
}

/// What the word that says "open" or "closed" says on hover: what holds, and
/// what a click on it does. For the tag as it stands in the header.
pub fn access_words(tag: &Tag) -> Vec<String> {
    let (holds, click) = if is_isolated(tag) {
        (t!("tag.isolated_about"), t!("tag.click_opens"))
    } else if tag.look != TagLook::Unasked {
        (t!("tag.open_about"), t!("tag.click_closes"))
    } else if *tag == unasked_tag() {
        (t!("tag.simple_unasked_about"), t!("tag.click_closes"))
    } else if *tag == auto_mode_tag(true) {
        (t!("tag.auto_mode_rests_about"), t!("tag.click_closes"))
    } else {
        (t!("tag.auto_mode_about"), t!("tag.click_closes"))
    };
    vec![holds.into_owned(), click.into_owned()]
}

/// The tag of an isolated pane (`docs/SPEC.md`, "Isolierte Panes"), "closed":
/// Mimir gives it to no AI client. Quiet like "Server", for it is no state that waits
/// for the user, and like "Server" it never gives way: the name is cut
/// before it, so that isolation is seen at every width. On a pane of a
/// server it stands right after "Server".
pub fn isolated_tag() -> Tag {
    steadfast("tag.isolated", TagLook::Quiet)
}

/// The tag of an isolated pane in a header too narrow for its word
/// (`docs/SPEC.md`, "Kennzeichen \"isoliert\""; owner's decision D9): the
/// sign alone, in the same hairline, with the word on hover
/// ([`hover_words`]). It never gives way either.
pub fn isolated_sign_tag() -> Tag {
    steadfast("tag.isolated_sign", TagLook::Quiet)
}

/// Whether a tag is the one of an isolated pane, as a word
/// ([`isolated_tag`]) or as its sign ([`isolated_sign_tag`]).
pub fn is_isolated(tag: &Tag) -> bool {
    *tag == isolated_tag() || *tag == isolated_sign_tag()
}

/// The tag of a pane whose session the user isolated in another window
/// (`docs/SPEC.md`, "Dieselbe Sitzung in zwei Fenstern"): no AI client
/// reaches it here either. In the look of "isolated", in words of its own, for
/// this window has nothing to switch off. It never gives way.
pub fn isolated_elsewhere_tag() -> Tag {
    steadfast("tag.isolated_elsewhere", TagLook::Quiet)
}

/// Whether a tag says that the user isolated the pane, in this window
/// ([`is_isolated`]) or in another one ([`isolated_elsewhere_tag`]): what a
/// place with room for one sign alone goes by.
pub fn says_isolated(tag: &Tag) -> bool {
    is_isolated(tag) || *tag == isolated_elsewhere_tag()
}

/// The words a tag says on hover: what "isolated" means and what it does not,
/// for the word and for its sign, beginning with the word, and until when a pane
/// is withheld; `None` for a tag that says all in its own words.
pub fn hover_words(tag: &Tag) -> Option<String> {
    if is_isolated(tag) {
        return Some(t!("tag.isolated_about").into_owned());
    }
    if *tag == isolated_elsewhere_tag() {
        return Some(t!("tag.isolated_elsewhere_about").into_owned());
    }
    if *tag == box_tag() {
        return Some(t!("tag.box_about").into_owned());
    }
    if *tag == unchecked_tag() {
        return Some(t!("tag.unchecked_about").into_owned());
    }
    is_withheld(tag).then(|| t!("tag.withheld_about").into_owned())
}

/// The tag of a pane a seal keeps from AI clients until the vault is open
/// (`docs/SPEC.md`, "Siegel über Einträge, die Rechte geben oder etwas
/// verbergen"): the entry that said its session was not isolated carries
/// no seal that can be checked now. It is no isolation the user chose, so
/// it looks different from "isolated": a dashed hairline ([`TagLook::Withheld`])
/// and words of its own. Like "isolated" it never gives way, so its words are
/// short: the sidebar shows them whole at every width and text size. The
/// rest is said on hover ([`hover_words`]).
pub fn withheld_tag() -> Tag {
    steadfast("tag.withheld", TagLook::Withheld)
}

/// The tag of such a pane where opening the vault would not let it through:
/// the vault is open, or there is none, and the entry of its session or its
/// profile carries no seal that holds. The same dashed hairline, and as
/// short; what lets it through (the user's yes on the page "AI") is said on
/// hover.
pub fn unchecked_tag() -> Tag {
    steadfast("tag.unchecked", TagLook::Withheld)
}

/// Whether a tag is the one of a pane a seal keeps back ([`withheld_tag`],
/// [`unchecked_tag`]).
pub fn is_withheld(tag: &Tag) -> bool {
    tag.look == TagLook::Withheld
}

/// Whether a tag never gives way where room is short: "Server", "isolated"
/// and "locked until the vault is open". The mark of simple AI commands
/// that run unasked has a look of its own ([`TagLook::Unasked`]) and never
/// gives way either.
pub fn is_steadfast(tag: &Tag) -> bool {
    is_server(tag) || is_isolated(tag) || *tag == isolated_elsewhere_tag() || is_withheld(tag)
}

/// The mark of a pane whose simple AI commands run unasked
/// (`docs/SPEC.md`, "Einfache Befehle ohne Frage, je Pane").
pub fn unasked_tag() -> Tag {
    steadfast("tag.simple_unasked", TagLook::Unasked)
}

/// The mark of a pane in auto mode, or of one whose auto mode rests
/// (`docs/SPEC.md`, "Automodus eines Panes").
pub fn auto_mode_tag(rests: bool) -> Tag {
    let key = if rests {
        "tag.auto_mode_rests"
    } else {
        "tag.auto_mode"
    };
    steadfast(key, TagLook::Unasked)
}

/// The tag of a pane that runs in a box (`docs/SPEC.md`, "Laufzeit eines
/// Panes"): what works elsewhere and not here is on purpose, and the hover
/// says what. Quiet, and it gives way like the tags of the agent.
pub fn box_tag() -> Tag {
    Tag::quiet(t!("tag.box").into_owned())
}

/// Whether a tag keeps its place at every width: a steadfast one
/// ([`is_steadfast`]) or the mark of what an AI may do unasked.
pub fn never_gives_way(tag: &Tag) -> bool {
    tag.look == TagLook::Unasked || is_steadfast(tag) || *tag == open_tag()
}

/// The words of every tag that never gives way ([`never_gives_way`]), by
/// their keys.
const NEVER_GIVE_WAY: [&str; 10] = [
    "tag.server",
    "tag.open",
    "tag.isolated",
    "tag.isolated_sign",
    "tag.isolated_elsewhere",
    "tag.withheld",
    "tag.unchecked",
    "tag.simple_unasked",
    "tag.auto_mode",
    "tag.auto_mode_rests",
];

/// A tag that never gives way. All of them are made here, so that none is
/// missing where the sidebar asks how wide the widest is.
fn steadfast(key: &'static str, look: TagLook) -> Tag {
    debug_assert!(NEVER_GIVE_WAY.contains(&key), "{key}");
    Tag {
        text: t!(key).into_owned(),
        look,
    }
}

/// Those of them that are rare and long. They do not say how narrow the sidebar
/// can be made: with them its edge would stop a few pixels under the width it
/// has at first. In a narrower one they break within themselves and stay whole
/// (`crate::sidebar`).
const RARE_AND_LONG: [&str; 2] = ["tag.isolated_elsewhere", "tag.auto_mode_rests"];

/// How wide the widest single tag that never gives way is, at the default
/// text size and in any language of the interface, but for those that are rare
/// and long ([`RARE_AND_LONG`]): a number that hangs on no pane and stays when
/// the language changes.
pub fn widest_never_giving_way() -> f32 {
    let mut widest = 0_f32;
    for locale in ["de", "en"] {
        for key in NEVER_GIVE_WAY {
            if RARE_AND_LONG.contains(&key) {
                continue;
            }
            let tag = Tag::quiet(t!(key, locale = locale).into_owned());
            widest = widest.max(tag_width(&tag));
        }
    }
    widest
}

/// The tag of a pane with a highest level of its own that is lower than what
/// the switches of the levels let an AI do elsewhere (`docs/SPEC.md`,
/// "Höchste Stufe je Pane"); none for level 4, which takes nothing away.
/// Quiet: it says that less is allowed, and like the tags of the agent it
/// gives way where room is short, before "Server" and "isolated", behind
/// which it stands.
pub fn level_tag(highest: Level) -> Option<Tag> {
    let text = match highest {
        Level::Read => t!("tag.level_read"),
        Level::Navigate => t!("tag.level_navigate"),
        Level::Write => t!("tag.level_write"),
        Level::Run => return None,
    };
    Some(Tag::quiet(text.into_owned()))
}

/// The tag of a pane with sets of approvals switched on (`docs/SPEC.md`,
/// "Freigabe-Sets"): how many, for their names would take the room of the
/// name of the pane. None where there is none. Quiet like the tag of the
/// level: the commands of a set are named one by one, unlike the switch for
/// every simple command, which has a look of its own.
pub fn sets_tag(on: usize) -> Option<Tag> {
    match on {
        0 => None,
        1 => Some(Tag::quiet(t!("tag.sets_one").into_owned())),
        count => Some(Tag::quiet(t!("tag.sets", count = count).into_owned())),
    }
}

/// The quiet tag of a pane whose shell started with the profile's own
/// settings or as a clean shell (`docs/SPEC.md`, "Eigene
/// Shell-Einstellungen am Pane"); none for the host's own start.
pub fn shell_tag(shell: SshShell) -> Option<Tag> {
    let text = match shell {
        SshShell::Own => t!("tag.shell_own"),
        SshShell::Clean => t!("tag.shell_clean"),
        SshShell::Host => return None,
    };
    Some(Tag::quiet(text.into_owned()))
}

/// The short word for an agent, the same in every language: "CC" for
/// Claude Code, "OC" for OpenCode.
pub fn agent_short(kind: AgentKind) -> &'static str {
    match kind {
        AgentKind::ClaudeCode => "CC",
        AgentKind::OpenCode => "OC",
    }
}

/// The tags of a pane, in their order: the agent and its state, how many
/// subagents it runs (only where it runs some), `tx` where the pane is
/// held in a tmux session (`held`), and the host where one is given (the
/// header gives it; the sidebar does not, its rows stand under their host).
pub fn agent_tags(agent: Option<&PaneAgent>, held: bool, host: Option<&str>) -> Vec<Tag> {
    let mut tags = Vec::new();
    if let Some(agent) = agent {
        let short = agent_short(agent.kind);
        // Waiting for its own subagents is work: no lamp, and never done.
        let (word, look) = if agent.waits_for == Some(WaitsFor::Subagents) {
            (Some(t!("tag.subagents_wait").into_owned()), TagLook::Quiet)
        } else {
            match agent.state {
                AgentState::Working => (Some(t!("tag.working").into_owned()), TagLook::Quiet),
                AgentState::Waiting => {
                    let word = match agent.waits_for {
                        Some(WaitsFor::Permission) => t!("tag.waits_permission"),
                        _ => t!("tag.waits"),
                    };
                    (Some(word.into_owned()), TagLook::Waits)
                }
                AgentState::Done => (Some(t!("tag.done").into_owned()), TagLook::Quiet),
                AgentState::Unknown => (None, TagLook::Quiet),
            }
        };
        let text = match word {
            Some(word) => t!("tag.agent_state", agent = short, state = word).into_owned(),
            None => short.to_owned(),
        };
        tags.push(Tag { text, look });
        if agent.subagents > 0 {
            tags.push(Tag::quiet(
                t!("tag.subagents", count = agent.subagents).into_owned(),
            ));
        }
    }
    if held {
        tags.push(Tag::quiet(t!("tag.tmux").into_owned()));
    }
    if let Some(host) = host.map(str::trim).filter(|host| !host.is_empty()) {
        tags.push(Tag::quiet(host.to_owned()));
    }
    tags
}

/// The load per processor above which a host is strained, in hundredths:
/// more than 1.0 per processor.
pub const LOAD_PER_CPU_LIMIT: u64 = 100;
/// The share of memory in use above which a host is strained, in whole
/// percent: more than 90 %, which is from 91 % on.
pub const MEMORY_LIMIT_PERCENT: u8 = 90;

/// The tag of how loaded the host of a pane is: the load average over one
/// minute on the processors ("load 2.4/4") and the memory in use
/// ("RAM 52%"), what the host said of them. Strained above either limit,
/// else quiet. Numbers no host can have (no processor, more than all of
/// the memory) are not shown, whoever sent them; `None` if nothing is left
/// to show.
pub fn load_tag(load: &HostLoad) -> Option<Tag> {
    let cpu = load.cpu.filter(|cpu| cpu.cpus >= 1);
    let memory = load.memory_percent.filter(|share| *share <= 100);
    let cpu_text = cpu.map(|cpu| {
        t!(
            "tag.load_cpu",
            load = load_number(cpu.hundredths),
            cpus = cpu.cpus
        )
        .into_owned()
    });
    let memory_text = memory.map(|share| t!("tag.load_memory", percent = share).into_owned());
    let text = match (cpu_text, memory_text) {
        (Some(cpu), Some(memory)) => t!("tag.load_both", cpu = cpu, memory = memory).into_owned(),
        (Some(only), None) | (None, Some(only)) => only,
        (None, None) => return None,
    };
    let strained = cpu
        .is_some_and(|cpu| u64::from(cpu.hundredths) > LOAD_PER_CPU_LIMIT * u64::from(cpu.cpus))
        || memory.is_some_and(|share| share > MEMORY_LIMIT_PERCENT);
    let look = if strained {
        TagLook::Strained
    } else {
        TagLook::Quiet
    };
    Some(Tag { text, look })
}

/// A load average as a tag says it: below 10 with one decimal ("2.4", in
/// the decimal sign of the language), from 10 on as a whole number; both
/// rounded.
fn load_number(hundredths: u32) -> String {
    let hundredths = u64::from(hundredths);
    let tenths = (hundredths + 5) / 10;
    if tenths < 100 {
        format!("{}{}{}", tenths / 10, t!("tag.decimal_sign"), tenths % 10)
    } else {
        ((hundredths + 50) / 100).to_string()
    }
}

/// What the checking hook decided for the agent of a pane, in words: that
/// Claude Code asks its user because of Mimir now ("Mimir asks · rm"), or
/// how often Mimir denied and the rule of the last decision ("Mimir: 2
/// denied · ssh_files"). Fixed words, never what the call said; nothing
/// where nothing was decided ("Hooks prüfen (PreToolUse)").
pub fn check_words(checks: Option<&PaneChecks>) -> Option<(String, TagLook)> {
    let checks = checks?;
    // A rule is a fixed word of the core; anything else is not shown.
    let plain = |rule: Option<&str>| -> String {
        rule.filter(|rule| {
            (1..=32).contains(&rule.len())
                && rule
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
        })
        .unwrap_or("")
        .to_owned()
    };
    if checks.asking.is_some() {
        let rule = plain(checks.asking.as_deref());
        return Some((
            t!("tag.check_asking", rule = rule).into_owned(),
            TagLook::Waits,
        ));
    }
    // Lines of the hooks of this pane were lost: what Mimir says of its
    // agent may be wrong since, and that is said before a count of
    // denials.
    if checks.lost_lines > 0 {
        return Some((
            t!("tag.hook_lines_lost", count = checks.lost_lines).into_owned(),
            TagLook::Quiet,
        ));
    }
    (checks.denied > 0).then(|| {
        let rule = plain(checks.rule.as_deref());
        (
            t!("tag.check_denied", count = checks.denied, rule = rule).into_owned(),
            TagLook::Quiet,
        )
    })
}

/// The permission mode an agent says it runs in, in words
/// (`docs/SPEC.md`, "Der Modus des Agenten").
pub fn mode_words(mode: PermissionMode) -> String {
    match mode {
        PermissionMode::BypassPermissions => t!("tag.mode_bypass").into_owned(),
        PermissionMode::Other => t!("tag.mode_other").into_owned(),
        // The words of Claude Code itself: that is where they are set.
        known => t!("tag.mode", mode = known.word()).into_owned(),
    }
}

/// The quiet tag of a pane whose record keeps the prompts and answers of
/// its agent ("Aufzeichnung der Agenten").
pub fn prompts_tag() -> Tag {
    Tag::quiet(t!("tag.prompts_recorded").into_owned())
}

/// The tags of a pane with what the checking hook decided for its agent,
/// right after the tag of the agent, so that it is among the first to fit.
pub fn with_check_tag(mut tags: Vec<Tag>, checks: Option<&PaneChecks>) -> Vec<Tag> {
    if let Some((text, look)) = check_words(checks) {
        let at = tags.len().min(1);
        tags.insert(at, Tag { text, look });
    }
    tags
}

/// One cell of the small type in pixels at the default text size, as a
/// tag is counted: a little more than the typeface takes, so that what is
/// counted to fit does fit.
const CELL_SMALL: f32 = INDENT / 2. * TEXT_SMALL / TEXT_SIZE;
/// The hairline of a chip on each side.
const HAIRLINE: f32 = 1.;
/// The room between two tags, and between the name and the first.
pub const TAG_GAP: f32 = PAD_SMALL;

/// How wide a tag is at the default text size: its words, the room
/// inside its hairline and the hairline.
pub fn tag_width(tag: &Tag) -> f32 {
    tag.text.chars().count() as f32 * CELL_SMALL + 2. * (PAD_SMALL + HAIRLINE)
}

/// The tags that fit into `room` pixels at the default text size, from
/// the front: a tag that has no room ends the row, and nothing behind it
/// takes its place. Each tag counts the gap before it.
pub fn fitting(tags: &[Tag], room: f32) -> Vec<Tag> {
    let mut left = room;
    let mut kept = Vec::new();
    for tag in tags {
        let width = TAG_GAP + tag_width(tag);
        if width > left {
            break;
        }
        left -= width;
        kept.push(tag.clone());
    }
    kept
}

/// A tag as it is drawn, with its words on hover where it has some
/// ([`hover_words`]). `selector` names it for tests, and it is the id of a
/// tag with words on hover.
pub fn chip_with_hover(tag: &Tag, selector: String) -> AnyElement {
    match hover_words(tag) {
        Some(words) => chip(tag, selector.clone())
            .id(selector)
            .tooltip(hover(vec![words]))
            .into_any_element(),
        None => chip(tag, selector).into_any_element(),
    }
}

/// What builds the words something says on hover, a line each, in the look
/// of the words of a tag: for `tooltip` of an element with an id. The strip
/// at the top of the window says what a tab and a control of the window
/// are with it (`crate::workspace`), so that every hover in the chrome
/// looks the same.
pub fn hover(lines: Vec<String>) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView {
    move |_, cx| {
        let lines = lines.clone();
        cx.new(|_| HoverWords { lines }).into()
    }
}

/// How wide the words of a tag on hover are laid out.
const HOVER_WIDTH: f32 = 320.;

/// The words of a tag on hover: small, in a hairline on the raised
/// surface, like the tag they explain.
struct HoverWords {
    lines: Vec<String>,
}

impl Render for HoverWords {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "tag-hover".to_owned())
            .px(m(PAD_SMALL))
            .rounded(m(RADIUS))
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(SURFACE_RAISED))
            .text_size(m(TEXT_SMALL))
            .text_color(rgb(TEXT_MUTED))
            // A width of its own: a tooltip is given the least room its
            // words fit in, and these are a sentence.
            .w(m(HOVER_WIDTH))
            .children(self.lines.iter().cloned().map(|line| div().child(line)))
    }
}

/// A tag as it is drawn. `selector` names it for tests.
pub fn chip(tag: &Tag, selector: String) -> Div {
    let chip = div()
        .debug_selector(move || selector)
        .flex_none()
        .px(m(PAD_SMALL))
        .rounded(m(RADIUS))
        .border_1()
        .whitespace_nowrap()
        .text_size(m(TEXT_SMALL))
        .child(tag.text.clone());
    match tag.look {
        TagLook::Quiet => chip.border_color(rgb(LINE)).text_color(rgb(TEXT_FAINT)),
        // Quiet, but not to be overlooked: what an AI may do here unasked.
        TagLook::Unasked => chip
            .border_color(rgb(TEXT_FAINT))
            .text_color(rgb(TEXT_MUTED)),
        // The lamp: the one tag with a fill.
        TagLook::Waits => chip
            .border_color(rgb(WAITING))
            .bg(rgb(WAITING))
            .text_color(rgb(ON_LAMP)),
        // A warning, not a lamp: no fill, and the weight says it without
        // the colour.
        TagLook::Strained => chip
            .border_color(rgb(WAITING))
            .text_color(rgb(WAITING))
            .font_weight(FontWeight::BOLD),
        // Held back, not chosen: the hairline dashed.
        TagLook::Withheld => chip
            .border_dashed()
            .border_color(rgb(TEXT_FAINT))
            .text_color(rgb(TEXT_MUTED)),
    }
}
