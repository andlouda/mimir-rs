//! The window as the gate of the control interface sees it.
//!
//! The gate in the core has decided before anything arrives here: access
//! is on, the level is on, the pane is not isolated, the user has confirmed
//! what needs confirming, and the call is in the audit log. The window
//! carries out and never widens: a pane that is isolated or not there is
//! refused here once more, by the same words, whatever let the call
//! through.
//!
//! What a client is told of the agent in a pane is made here from what
//! the core reports: which agent it is and where it works, as the process
//! of the pane says. What the core reports of the agent's session stays
//! here, all of it. A session is found by its directory, and the newest
//! file there may have been written by an agent in another pane, an
//! isolated one included: until a session can be tied to its pane for
//! certain, what an agent said and does is for the user's own eyes, in
//! the agent panel. The exceptions are `read_inbox` (that an agent waits,
//! and no more) and the state of each agent in `list_panes`, both by the
//! one rule of the core: a state from the hooks of a pane on this machine
//! is told, every other state is unknown to every client (see
//! `Workspace::told_agents`).

use mimir_core::access::{
    AnswerWay, Carried, Check, Confirmation, Offer, Refusal, Role, Shown, Verdict, Void,
};
use mimir_proto::control::{
    AgentInfo, Change, FolderInfo, NamedKey, PaneInfo, ProfileInfo, RefusalCode, Side, Tool,
    MAX_AGENT_DIRECTORY, THIS_MACHINE,
};
use mimir_proto::hidden::{is_emoji_style, misleads};
use mimir_proto::{AgentReport, PaneId, Request, Response};
use mimir_term::{encode_key, KeyModifiers};
use rust_i18n::t;
use tokio::sync::oneshot;

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    canvas, div, point, prelude::*, px, rgb, App, Context, Div, MouseButton, Pixels, ScrollHandle,
    Window,
};

use super::{AllowAi, RefuseAi, ShowQuestions, Workspace};
use crate::agent_panel::cleaned;
use crate::ai_page::as_asked;
use crate::desktop_notice::question_notice;
use crate::overview_page::OverviewView;
use crate::pane_names::{self, SessionKey};
use crate::split::Edge;
use crate::theme;

/// The bytes a named key sends for a terminal in the given mode: what
/// `encode_key` gives for it, the one table of key sequences, as for a key
/// the user types. Only the names of the keys are mapped here.
fn key_bytes(key: NamedKey, application_cursor: bool) -> Option<Vec<u8>> {
    let none = KeyModifiers::default();
    let (name, modifiers) = match key {
        NamedKey::Up => ("up", none),
        NamedKey::Down => ("down", none),
        NamedKey::Left => ("left", none),
        NamedKey::Right => ("right", none),
        NamedKey::Home => ("home", none),
        NamedKey::End => ("end", none),
        NamedKey::PageUp => ("pageup", none),
        NamedKey::PageDown => ("pagedown", none),
        NamedKey::Tab => ("tab", none),
        NamedKey::ShiftTab => (
            "tab",
            KeyModifiers {
                shift: true,
                ..none
            },
        ),
        NamedKey::Backspace => ("backspace", none),
        NamedKey::Delete => ("delete", none),
        NamedKey::Escape => ("escape", none),
        NamedKey::CtrlC => (
            "c",
            KeyModifiers {
                control: true,
                ..none
            },
        ),
        NamedKey::CtrlD => (
            "d",
            KeyModifiers {
                control: true,
                ..none
            },
        ),
    };
    encode_key(name, None, modifiers, application_cursor)
}

/// Where the answer to a tool goes.
pub type Answer = oneshot::Sender<Result<Carried, Refusal>>;

/// What the desktop is told a question about a held call of an agent is
/// about, in the place of the name of a tool (`question_notice`).
const HELD_TOOL: &str = "held_call";

/// Who has a pane opened that is to hear which pane it became. Said by
/// the one who asks, never read off the fact that somebody listens: the
/// user's own resume of an earlier session listens too, and its pane is
/// the user's (finding R5-M3 of the review of the earlier sessions).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opener {
    /// The user, in the window.
    User,
    /// A client of the control interface, through a tool.
    Client,
}

/// Who opens a pane, and where the answer goes.
pub type Opened = (Opener, Answer);

/// What the gate asks of the window.
pub enum Ask {
    /// Every pane there is, isolated ones included: the gate leaves those
    /// out and counts them.
    Panes(oneshot::Sender<Vec<PaneInfo>>),
    /// Carry out a tool that passed every check of the gate.
    CarryOut(Tool, Answer),
    /// The same for `Tool::OpenPane`, with a pane that begins in this
    /// directory of this machine: where the shell of the pane it comes from
    /// stands. The gate says it, as the system told it; no client names one.
    OpenIn {
        tool: Tool,
        directory: String,
        reply: Answer,
    },
    /// The Git remote of the directory each of these panes works in, for the
    /// panes whose remote is known. Panes that are isolated or gone are
    /// not asked and not answered.
    Remotes {
        panes: Vec<u64>,
        answer: oneshot::Sender<Vec<(u64, String)>>,
    },
    /// The same question as `Confirm`, with the answers `offer` says.
    ConfirmOffer {
        id: u64,
        question: Confirmation,
        offer: Offer,
        answer: oneshot::Sender<Verdict>,
        /// Told when the question stands before the user; the gate counts
        /// the user's time from then.
        shown: Shown,
    },
    /// Ask the user whether a client may do this. `id` names the question
    /// for taking it back.
    Confirm {
        id: u64,
        question: Confirmation,
        answer: oneshot::Sender<bool>,
        shown: Shown,
    },
    /// Whether the shell of the pane waits at its prompt, as its host says.
    ShellWaits {
        pane: u64,
        answer: oneshot::Sender<Option<bool>>,
    },
    /// The line at the cursor of the pane as its screen shows it.
    CursorLine {
        pane: u64,
        answer: oneshot::Sender<Option<String>>,
    },
    /// Whether the program in the pane has asked for pasted text to be
    /// marked (bracketed paste), as the terminal of the pane saw it, and
    /// takes it as text: no Escape was typed in its line.
    BracketedPaste {
        pane: u64,
        answer: oneshot::Sender<Option<bool>>,
    },
    /// Whether the program in the pane has switched to the alternate
    /// screen, as the terminal of the pane saw it.
    AlternateScreen {
        pane: u64,
        answer: oneshot::Sender<Option<bool>>,
    },
    /// Write the text of a client into the pane as pasted text and in no
    /// other way (`Request::PasteAsText`): the gate let it through because
    /// the program takes pasted text.
    WriteAsPaste {
        pane: u64,
        text: String,
        reply: Answer,
    },
    /// Whether the forward of this profile on this port of this machine,
    /// as it stands now, is one a client opened and nobody has ended or
    /// replaced since (`client_forwards`).
    ForwardOfAClient {
        profile: String,
        local_port: u16,
        answer: oneshot::Sender<bool>,
    },
    /// The gate no longer waits for the answer to this question: the
    /// client is gone or the time is up. A yes that came later would carry
    /// nothing out, so the question leaves the window.
    Withdraw { id: u64 },
    /// The user answered a question with more than "once", and no more came of
    /// it: said at the bottom, with why.
    NoMoreThanOnce(Void),
    /// The core handed text of a client (`wrote`), or an Enter alone, to the
    /// agent in this pane: said at the bottom like every other way in, never
    /// what it was.
    Talked { pane: u64, wrote: bool },
}

/// A question that waits for the user.
pub(super) struct Question {
    id: u64,
    question: Confirmation,
    answer: Responder,
    /// Tells the gate when the user can see the question; it holds how
    /// long the user then has.
    shown: Shown,
    /// When the question came to the front of the bar while the window
    /// was the active one, by the window's clock. Its time runs from then.
    since: Option<Instant>,
    /// Since when it stands as it does now: from `since`, or from when the
    /// user last changed what it offers. Answers count [`ANSWER_REST`]
    /// after that.
    unchanged: Option<Instant>,
    /// Where its text is scrolled to.
    scroll: ScrollHandle,
    /// How much of its text the user has had in view, as the frames that
    /// were drawn say.
    reach: Rc<Cell<Reach>>,
    /// When the user last went on in the text with the key for "yes"; a yes
    /// counts [`ANSWER_REST`] after that.
    read_on: Option<Instant>,
    /// It asks about a call of an agent that Mimir's checking hook holds,
    /// and about no call of an AI client (`held_calls`): what it says of it.
    held: Option<HeldWords>,
    /// The user closed it without an answer. It stands behind every question that is not
    /// hidden, answers nothing, and comes back by the row that counts the
    /// hidden ones.
    hidden: bool,
    /// When its time is over whatever the window did with it, by the
    /// window's clock: for a held call, whose time the core counts from the
    /// moment it took the question (finding M7 of the review of `w-ask`: a
    /// question that waited behind another showed all of its time and was
    /// gone long before). `None`: its time runs from `since`.
    ends: Option<Instant>,
}

/// What the question about a held call of an agent says beside the call
/// itself (`docs/SPEC.md`, "Mimir fragt im eigenen Fenster: halten statt
/// fragen"): fixed words of Mimir's, nothing an agent wrote.
pub(super) struct HeldWords {
    /// The tool of the agent, as Claude Code names it.
    pub(super) tool: String,
    /// The rule that asks, as the judge names it.
    pub(super) rule: String,
    /// No AI client may say yes to it.
    pub(super) only_user: bool,
    /// The text of the call is not all of it.
    pub(super) cut: bool,
    /// The working directory the call runs in, where the hook knew it. A
    /// path an agent chose: shown in a frame of its own.
    pub(super) directory: Option<String>,
    /// The names of the fields of the call that Mimir neither judges nor
    /// shows; a yes covers them unseen.
    pub(super) more: Vec<String>,
    /// The agent asks the same question in the terminal of the pane; after
    /// an answer here the core presses the key there.
    pub(super) terminal: bool,
    /// Such a question whose key the core cannot press: the terminal has
    /// to be answered by hand.
    pub(super) by_hand: bool,
}

impl Question {
    /// Whether an answer counts at `now`: the question has stood before the
    /// user, as it is, for [`ANSWER_REST`]. One the user could not see yet
    /// takes none.
    fn takes_answers(&self, now: Instant) -> bool {
        crate::answer_rest::rested(self.unchanged, now)
    }

    /// Whether a yes of any kind counts at `now`: an answer does, and the
    /// end of the text was in view (`docs/SPEC.md`, "Kein Ja, bevor das Ende
    /// zu sehen war"). A no never waits for that.
    fn takes_yes(&self, now: Instant) -> bool {
        self.takes_answers(now)
            && self.reach.get().end_seen
            && self
                .read_on
                .is_none_or(|last| now.saturating_duration_since(last) >= ANSWER_REST)
    }
}

/// How much of the text of a question was in view. Both only ever become
/// true: what the user has seen stays seen, and the label in the place of
/// the yes keeps its room, so that no button moves under the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Reach {
    /// The text was longer than its room.
    long: bool,
    /// Its last character was in view: the text fits, or it was scrolled to
    /// its end.
    pub(super) end_seen: bool,
}

impl Reach {
    /// After a frame in which the text could be scrolled by `most` and
    /// stood `down` from its beginning.
    pub(super) fn after(self, most: Pixels, down: Pixels) -> Self {
        // Less than a pixel is rounding and hides no line.
        let end = down + px(1.) >= most;
        Self {
            long: self.long || !end,
            end_seen: self.end_seen || end,
        }
    }
}

/// A part of a question.
enum Part {
    /// Mimir's own words. What a client or a host brings into them is a name
    /// or an address in the form the gate checked, or stands in quotation
    /// marks it cannot close (`as_asked`).
    Words(String),
    /// What a client, a program or a host wrote, whole, in a frame of its
    /// own under Mimir's word for it: nothing in the frame can pass for a
    /// word of Mimir's (finding P2 of the fifth review).
    Framed { label: String, text: String },
}

/// Where the user's answer goes, and which answers are offered.
enum Responder {
    /// Yes or no.
    Plain(oneshot::Sender<bool>),
    /// The answers the offer names.
    Offered(Offer, oneshot::Sender<Verdict>),
}

impl Responder {
    /// Hands the answer on. A plain question takes every answer but no for
    /// a yes; an offered one takes only what it offered, and no for the
    /// rest.
    fn send(self, verdict: Verdict) {
        match self {
            Responder::Plain(answer) => {
                let _ = answer.send(verdict != Verdict::Refuse);
            }
            Responder::Offered(offer, answer) => {
                let verdict = if offer.offers(verdict) {
                    verdict
                } else {
                    Verdict::Refuse
                };
                let _ = answer.send(verdict);
            }
        }
    }

    /// What the question offers; a plain one offers once and no.
    fn offer(&self) -> Offer {
        match self {
            Responder::Plain(_) => Offer::Once,
            Responder::Offered(offer, _) => *offer,
        }
    }
}

pub use crate::answer_rest::ANSWER_REST;

/// The most of the window's height the bar with a question takes: the panes
/// keep the other half, and the text scrolls (`docs/SPEC.md`, "Keine Rückfrage
/// von Mimir hält die App an").
pub const QUESTION_SHARE: f32 = 0.5;
/// What it may take all the same in a window so low that half of it holds
/// neither the text nor the answers, at the usual size of the text.
const QUESTION_ROOM: f32 = 260.;
/// The most of the window's height it takes even then.
const QUESTION_SHARE_LOW: f32 = 0.9;
/// The keys that bring the hidden questions back.
pub const SHOW_QUESTIONS_KEYS: &str = "ctrl-shift-alt-j";
/// How many lines of the question the answers always leave in view.
pub const QUESTION_LINES: f32 = 2.;

/// How high the bar with a question may be in a window of this height, with a
/// text of this scale.
pub fn question_most(height: f32, scale: f32) -> f32 {
    let low = (QUESTION_ROOM * scale).min(height * QUESTION_SHARE_LOW);
    (height * QUESTION_SHARE).max(low)
}

/// The same in this window.
pub(super) fn question_room(window: &Window) -> Pixels {
    let height = f32::from(window.viewport_size().height);
    px(question_most(height, theme::scale(window)))
}

/// How long the user has left to answer, as the bar says it.
/// In whole seconds, rounded up: "0 s" only once the time is up.
pub fn time_left_text(left: Duration) -> String {
    let seconds = left.as_secs() + u64::from(left.subsec_nanos() > 0);
    t!("question.left", seconds = seconds).into_owned()
}

/// How often the bar is drawn anew while a question stands.
const QUESTION_TICK: Duration = Duration::from_secs(1);

/// From how many blanks in a row on a text in a question shows a mark that
/// says how many there are. Fewer stand as they are.
pub const BLANK_RUN: usize = 3;

/// The signs [`visible_text`] writes for keys and for a run of blanks. One
/// that stands in the text itself is written as its code, so that a text
/// cannot say a key or blanks that are not there.
const SIGNS: [char; 5] = ['⏎', '⇥', '␣', '⟨', '⟩'];

/// The whole text of a client, or a line of a program, as a question shows
/// it: every key in it named, a run of [`BLANK_RUN`] blanks or more as one
/// mark with their number, and every character that does not show or that
/// misleads ([`misleads`]) written as its code. No line break, no escape
/// sequence and nothing that hides reaches the screen as itself, and blanks
/// push nothing out of sight.
pub fn visible_text(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            ' ' => {
                let mut count = 1;
                while characters.next_if_eq(&' ').is_some() {
                    count += 1;
                }
                if count < BLANK_RUN {
                    shown.extend(std::iter::repeat_n(' ', count));
                } else {
                    shown.push_str(&format!("⟨␣×{count}⟩"));
                }
            }
            '\n' | '\r' => shown.push('⏎'),
            '\t' => shown.push('⇥'),
            '\u{7f}' => shown.push_str("^?"),
            control if (control as u32) < 0x20 => {
                shown.push('^');
                shown.push(char::from(control as u8 + 0x40));
            }
            coded if misleads(coded) || SIGNS.contains(&coded) => {
                shown.extend(coded.escape_unicode())
            }
            other => shown.push(other),
        }
    }
    shown
}

/// How long a text of a client is, in words: its characters and its lines.
/// A line break at the end starts no further line, and the two characters
/// of one break count as one.
fn size_words(text: &str) -> String {
    let count = text.chars().count();
    let one_break = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines = one_break.lines().count();
    let words = if lines > 1 {
        t!("question.size", count = count, lines = lines)
    } else {
        t!("question.size_one_line", count = count)
    };
    words.into_owned()
}

/// The warning of what the gate found, with every danger named; empty if
/// it found none.
fn danger_words(check: &Check) -> String {
    if check.dangers.is_empty() {
        return String::new();
    }
    let named: Vec<String> = check
        .dangers
        .iter()
        .map(crate::ai_page::danger_name)
        .collect();
    t!("question.danger", dangers = named.join(", ")).into_owned()
}

/// The one answer for a pane a client may not reach, whether it is
/// isolated or does not exist. The gate says the same.
pub(super) const UNKNOWN_PANE: &str = "There is no such pane.";

/// What a call is told that names a folder that is not there.
const NO_FOLDER: &str = "There is no such folder.";

pub(super) fn refusal(code: RefusalCode, message: &str) -> Refusal {
    Refusal {
        code,
        message: message.to_owned(),
    }
}

/// The answer to input of a client for a pane that did not take all of what
/// the user typed last.
fn line_is_the_users() -> Refusal {
    refusal(
        RefusalCode::Busy,
        "Part of what the user typed into this pane did not arrive. Nothing was sent: the pane \
         takes input of clients again once something the user types there arrives.",
    )
}

/// Whether a program would take some of this text as key presses.
fn has_keys(text: &str) -> bool {
    text.chars()
        .any(|character| character != '\t' && character.is_control())
}

/// A part of a question as it is drawn. What a client, a program or a host
/// wrote stands in the terminal's typeface on a ground and in a frame of its
/// own, under Mimir's label: whatever it says, it is not a word of Mimir's.
fn question_part((place, part): (usize, Part)) -> Div {
    match part {
        Part::Words(words) => div().w_full().child(words),
        Part::Framed { label, text } => div()
            .w_full()
            .flex()
            .flex_col()
            .child(div().text_color(rgb(theme::TEXT_MUTED)).child(label))
            .child(
                div()
                    .debug_selector(move || format!("ai-question-frame-{place}"))
                    .w_full()
                    .px(theme::m(theme::PAD_SMALL))
                    .border_1()
                    .border_color(rgb(theme::LINE))
                    .bg(rgb(theme::GROUND))
                    .font_family(theme::MONO_FONT)
                    .child(text),
            ),
    }
}

/// What the core reports of an agent, as a client is told it: which agent
/// it is and where it works. The session in the report is dropped here and
/// nothing of it goes on: not what the agent said, not what was typed to
/// it, not what it does, not how much there is, not the name of the file.
pub(super) fn agent_info(report: AgentReport) -> AgentInfo {
    let AgentReport {
        kind,
        directory,
        // Whose session this is cannot be told for certain. It ends here.
        session: _,
    } = report;
    AgentInfo {
        kind,
        directory: directory.as_deref().and_then(told_directory),
    }
}

/// The directory of an agent as a client is told it: cleaned like every
/// text from a host, and only if it is one line of no more than a path
/// has. The core hands on no other; here it holds whatever handed it on.
/// A directory that does not fit is not told changed, but not at all.
fn told_directory(directory: &str) -> Option<String> {
    // These two would fall away without a mark.
    if directory.chars().any(is_emoji_style) {
        return None;
    }
    let clean = cleaned(directory);
    let fits =
        !clean.is_empty() && clean.len() <= MAX_AGENT_DIRECTORY && !clean.contains(['\n', '\t']);
    fits.then_some(clean)
}

impl Workspace {
    /// Answers the gate. Everything a client has the window do comes
    /// through here, and so under the one rule of `users_place`: the
    /// keyboard, the page the user has open and the user's own pane stay
    /// as they are.
    pub fn handle_ask(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        self.for_client(window, cx, |this, window, cx| {
            this.answer_ask(ask, window, cx)
        });
    }

    fn answer_ask(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        match ask {
            Ask::Panes(reply) => {
                let _ = reply.send(self.pane_infos());
            }
            Ask::CarryOut(tool, reply) => self.carry_out(tool, reply, window, cx),
            Ask::OpenIn {
                tool,
                directory,
                reply,
            } => {
                self.wished_directory = Some(directory);
                self.carry_out(tool, reply, window, cx);
                // For that pane and no other, also if none was asked for.
                self.wished_directory = None;
            }
            Ask::Remotes { panes, answer } => self.remotes_for(panes, answer, window, cx),
            Ask::ShellWaits { pane, answer } => self.shell_waits_for(pane, answer, window, cx),
            Ask::CursorLine { pane, answer } => {
                // Only of a pane a client may reach.
                let id = PaneId(pane);
                let line = if self.isolated.contains(&id) {
                    None
                } else {
                    self.panes
                        .get(&id)
                        .map(|held| held.view.read(cx).terminal().line_at_cursor())
                };
                let _ = answer.send(line);
            }
            Ask::BracketedPaste { pane, answer } => {
                // Only of a pane a client may reach.
                let id = PaneId(pane);
                let bracketed = if self.isolated.contains(&id) {
                    None
                } else {
                    self.panes
                        .get(&id)
                        .map(|held| held.view.read(cx).terminal().bracketed_paste())
                        .map(|marked| marked && !self.escaped.contains(&id))
                };
                let _ = answer.send(bracketed);
            }
            Ask::AlternateScreen { pane, answer } => {
                // Only of a pane a client may reach.
                let id = PaneId(pane);
                let alternate = if self.isolated.contains(&id) {
                    None
                } else {
                    self.panes
                        .get(&id)
                        .map(|held| held.view.read(cx).terminal().alternate_screen())
                };
                let _ = answer.send(alternate);
            }
            Ask::WriteAsPaste { pane, text, reply } => {
                self.write_as_paste(pane, text, reply, window, cx)
            }
            Ask::Confirm {
                id,
                question,
                answer,
                shown,
            } => self.put_question(id, question, Responder::Plain(answer), shown, window, cx),
            Ask::ConfirmOffer {
                id,
                question,
                offer,
                answer,
                shown,
            } => self.put_question(
                id,
                question,
                Responder::Offered(offer, answer),
                shown,
                window,
                cx,
            ),
            Ask::ForwardOfAClient {
                profile,
                local_port,
                answer,
            } => {
                let _ = answer.send(self.is_forward_of_a_client(&profile, local_port));
            }
            Ask::NoMoreThanOnce(why) => {
                let said = crate::void_texts::once_only(&why);
                self.say_void(said, why.reason.is_the_log(), cx);
            }
            Ask::Talked { pane, wrote } => {
                let said = if wrote {
                    t!("notice.ai_wrote", pane = pane)
                } else {
                    t!("notice.ai_entered", pane = pane)
                };
                self.note = Some(said.into_owned());
                cx.notify();
            }
            Ask::Withdraw { id } => {
                // Dropping the question tells whoever asked that it is gone.
                self.questions.retain(|question| question.id != id);
                // The next one comes to the front.
                self.show_front(window, cx);
                cx.notify();
            }
        }
    }

    /// Puts a question before the user, unless it is about a pane no client
    /// may reach: then the answer is no.
    ///
    /// While the window is not the active one, the user cannot see the
    /// bar: the desktop is told that a client asks, by the tool and the
    /// number of the pane alone, and the window asks for attention.
    fn put_question(
        &mut self,
        id: u64,
        question: Confirmation,
        answer: Responder,
        shown: Shown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reachable =
            question.tool.pane().map(PaneId).is_none_or(|pane| {
                self.panes.contains_key(&pane) && !self.isolated.contains(&pane)
            });
        if reachable {
            if !window.is_window_active() {
                // The number the question itself names, and the log after
                // it: one pane has one number in all that is said of a
                // call.
                self.notifier
                    .show(&question_notice(question.tool.name(), question.tool.pane()));
                window.request_attention();
            }
            self.queue_question(Question {
                id,
                question,
                answer,
                shown,
                since: None,
                unchanged: None,
                scroll: ScrollHandle::new(),
                reach: Rc::default(),
                read_on: None,
                held: None,
                hidden: false,
                ends: None,
            });
            self.show_front(window, cx);
        } else {
            answer.send(Verdict::Refuse);
        }
        cx.notify();
    }

    /// Puts the question about a held call of the agent in `pane` before the
    /// user, in the bar of every other question and by its rules: the rest
    /// before an answer, no yes before the end of the text was in view, the
    /// two key chords, and never the keyboard of a pane. `what` is the
    /// command or path, which an agent wrote; it stands in a frame of its
    /// own. `answer` hears yes or no; where the question leaves the window
    /// without an answer (its pane is closed, the core says it is over) it
    /// is dropped, which is no answer.
    ///
    /// `false` if the question was not put: its pane is not one a question
    /// can stand for here.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn put_held_question(
        &mut self,
        id: u64,
        pane: PaneId,
        what: String,
        words: HeldWords,
        patience: Duration,
        answer: oneshot::Sender<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // An isolated pane has its question here as every other: the user
        // answers it, and no AI client is told of it or answers it (the
        // owner's decision of 1 January 2027; the core and the gate keep the
        // clients out).
        if !self.panes.contains_key(&pane) {
            return false;
        }
        if !window.is_window_active() {
            self.notifier
                .show(&question_notice(HELD_TOOL, Some(pane.0)));
            window.request_attention();
        }
        // The signal goes to nobody: the core counts the time of a held call
        // itself. The bar shows what is left of it.
        let (shown, _) = Shown::new(patience);
        // The form every question of the bar has. Nothing of it is a call of
        // a client: the words of the question are made from `held`.
        let question = Confirmation {
            client: mimir_core::access::ClientInfo {
                role: Role::BuiltIn,
                name: String::new(),
            },
            tool: Tool::RunCommand {
                pane: pane.0,
                command: what,
            },
            check: None,
            once: None,
        };
        self.queue_question(Question {
            id,
            question,
            answer: Responder::Plain(answer),
            shown,
            since: None,
            unchanged: None,
            scroll: ScrollHandle::new(),
            reach: Rc::default(),
            read_on: None,
            held: Some(words),
            hidden: false,
            // `patience` is what the core said is left of it right now.
            ends: Some(cx.background_executor().now() + patience),
        });
        self.show_front(window, cx);
        cx.notify();
        true
    }

    /// The core says something else of a held call whose question stands here:
    /// whether it can press the key in the terminal. `false` where none stands.
    /// A question whose words changed in front of the user rests anew, and is
    /// read to its end anew.
    pub(super) fn held_words_changed(
        &mut self,
        id: u64,
        words: &HeldWords,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(question) = self.questions.iter_mut().find(|one| one.id == id) else {
            return false;
        };
        let Some(held) = question.held.as_mut() else {
            return false;
        };
        if (held.terminal, held.by_hand) != (words.terminal, words.by_hand) {
            (held.terminal, held.by_hand) = (words.terminal, words.by_hand);
            question.reach = Rc::default();
            question.read_on = None;
            question.unchanged = None;
            self.show_front(window, cx);
            cx.notify();
        }
        true
    }

    /// Takes a question into the bar: behind those that stand, in front of
    /// those the user has hidden, which stay last.
    fn queue_question(&mut self, question: Question) {
        let hidden = self.questions.iter().position(|one| one.hidden);
        let at = hidden.unwrap_or(self.questions.len());
        self.questions.insert(at, question);
    }

    /// The user closes the question `id` without an answer (`docs/SPEC.md`,
    /// "Die Frage lässt sich schließen"): the one that stands at the front.
    /// Nothing is answered, and its time goes on: it goes behind the others, and the row that counts the
    /// hidden ones brings it back.
    fn hide_question(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let closable = self
            .questions
            .front()
            .is_some_and(|first| first.id == id && !first.hidden);
        if !closable {
            return;
        }
        if let Some(mut question) = self.questions.pop_front() {
            question.hidden = true;
            // What was seen and rested of it is not kept: when it comes
            // back it is read anew (finding M2 of the review of `w-ask`).
            question.reach = Rc::default();
            question.read_on = None;
            question.unchanged = None;
            self.questions.push_back(question);
        }
        self.question_words = None;
        self.show_front(window, cx);
        cx.notify();
    }

    /// Brings every hidden question back into the bar. Each rests anew when
    /// it takes the front ([`Workspace::rest_new_front`]): the buttons have
    /// just come under the pointer, and the one behind the first has not
    /// been read because the first was answered.
    fn show_hidden_questions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for question in &mut self.questions {
            if question.hidden {
                question.hidden = false;
                question.unchanged = None;
                question.read_on = None;
            }
        }
        // The row that counted them was the front: whichever question
        // stands there now takes it anew.
        self.question_front = None;
        self.show_front(window, cx);
        cx.notify();
    }

    /// **The rest starts anew with every question that takes the front**
    /// (finding M2 of the review of `w-ask`): after an answer, after a
    /// question was hidden, shown again, or taken away. A question that
    /// stood at the front before (it was hidden and came back) is as little
    /// read as one that never did: a key that is held down, or a second
    /// click, answered it with the yes meant for the one before.
    ///
    /// The rest itself begins once the user can see the question
    /// ([`Workspace::begin_front`]).
    fn rest_new_front(&mut self) {
        let front = self.questions.front().map(|first| first.id);
        if front == self.question_front {
            return;
        }
        self.question_front = front;
        if let Some(first) = self.questions.front_mut() {
            first.unchanged = None;
            first.read_on = None;
        }
    }

    /// Whether a question asks the user something now: one that is not hidden.
    pub(super) fn question_asks(&self) -> bool {
        self.questions.iter().any(|question| !question.hidden)
    }

    /// Hides the question that stands at the front. `false` where none does.
    pub(super) fn hide_front_question(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let front = self.questions.front().filter(|first| !first.hidden);
        let Some(id) = front.map(|first| first.id) else {
            return false;
        };
        self.hide_question(id, window, cx);
        true
    }

    /// The key for "show".
    pub(super) fn show_questions(
        &mut self,
        _: &ShowQuestions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.hidden_questions() > 0 {
            self.show_hidden_questions(window, cx);
        }
    }

    /// How many questions the user has hidden.
    pub fn hidden_questions(&self) -> usize {
        self.questions.iter().filter(|one| one.hidden).count()
    }

    /// Takes the question `id` out of the bar without an answer: whoever
    /// waits for its answer hears that it is gone.
    pub(super) fn withdraw_question(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.questions.len();
        self.questions.retain(|question| question.id != id);
        if self.questions.len() != before {
            self.show_front(window, cx);
            cx.notify();
        }
    }

    /// Starts the time of the question at the front of the bar, if the
    /// user can see it: the window is the active one. Only then is the gate
    /// told, and only once.
    pub(super) fn mark_front_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() {
            self.begin_front(window, cx);
        }
    }

    /// The question at the front stands before the user from now on, if it
    /// did not before.
    fn begin_front(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if let Some(first) = self.questions.front_mut() {
            // Its rest begins here as well where it took the front anew
            // (`rest_new_front`): `unchanged` is empty then.
            let rests_anew = first.unchanged.is_none();
            if first.since.is_none() {
                first.since = Some(now);
                first.shown.now();
            }
            if rests_anew {
                first.unchanged = Some(now);
                self.draw_when_answers_count(window, cx);
            }
        }
    }

    /// Draws the bar anew once the question takes answers: until then its
    /// buttons are pale.
    fn draw_when_answers_count(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(ANSWER_REST).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// After the questions changed: shows the one at the front, and keeps
    /// the clock of the bar going while a question stands and only then.
    fn show_front(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The questions changed: the bar that asks before an isolation is
        // lifted rests anew (`confirm_lift`).
        self.lift_rests_anew();
        self.preset_rests_anew();
        self.rest_new_front();
        if self.questions.is_empty() {
            self.question_clock = None;
            return;
        }
        self.mark_front_shown(window, cx);
        if self.question_clock.is_none() {
            self.question_clock = Some(cx.spawn_in(window, async move |this, cx| loop {
                cx.background_executor().timer(QUESTION_TICK).await;
                let standing = this.update_in(cx, |this, window, cx| {
                    if this.questions.is_empty() {
                        return false;
                    }
                    // A window that has become the active one shows its
                    // question now; the time left is drawn anew.
                    this.mark_front_shown(window, cx);
                    cx.notify();
                    true
                });
                if !matches!(standing, Ok(true)) {
                    break;
                }
            }));
        }
    }

    /// How long the user has left to answer the question that stands, by
    /// the window's clock; `None` if none stands. A question whose time has
    /// not begun has all of it.
    pub fn question_left(&self, cx: &App) -> Option<Duration> {
        let first = self.questions.front()?;
        // A held call has a fixed end, which the core counts.
        if let Some(ends) = first.ends {
            let now = cx.background_executor().now();
            return Some(ends.saturating_duration_since(now));
        }
        let patience = first.shown.patience();
        Some(match first.since {
            Some(since) => {
                let now = cx.background_executor().now();
                patience.saturating_sub(now.saturating_duration_since(since))
            }
            None => patience,
        })
    }

    /// `Ask::Remotes`: every pane that may be asked is asked at once, so
    /// the hosts answer side by side; what comes back is held to panes that
    /// are still there and not isolated.
    fn remotes_for(
        &mut self,
        panes: Vec<u64>,
        answer: oneshot::Sender<Vec<(u64, String)>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let asked: Vec<_> = panes
            .into_iter()
            .filter(|pane| {
                let id = PaneId(*pane);
                self.panes.contains_key(&id) && !self.isolated.contains(&id)
            })
            .map(|pane| {
                (
                    pane,
                    self.client.send(Request::PaneRemote { pane: PaneId(pane) }),
                )
            })
            .collect();
        cx.spawn_in(window, async move |this, cx| {
            let mut told = Vec::new();
            for (pane, response) in asked {
                if let Response::PaneRemote {
                    remote: Some(remote),
                } = response.await
                {
                    told.push((pane, remote));
                }
            }
            let _ = this.update(cx, |this, _| {
                told.retain(|(pane, _)| {
                    let id = PaneId(*pane);
                    this.panes.contains_key(&id) && !this.isolated.contains(&id)
                });
                let _ = answer.send(told);
            });
        })
        .detach();
    }

    /// `Ask::ShellWaits`: asks the core, which asks the host of the pane.
    /// A pane that is isolated or gone gets no answer that says yes.
    fn shell_waits_for(
        &mut self,
        pane: u64,
        answer: oneshot::Sender<Option<bool>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = PaneId(pane);
        if !self.panes.contains_key(&id) || self.isolated.contains(&id) {
            let _ = answer.send(None);
            return;
        }
        let response = self.client.send(Request::ShellWaits { pane: id });
        cx.spawn_in(window, async move |_, _| {
            let waits = match response.await {
                Response::ShellWaits { waits } => waits,
                _ => None,
            };
            let _ = answer.send(waits);
        })
        .detach();
    }

    /// How many of the offered words the standing question keeps for
    /// "commands that begin so": all of them unless the user shortened it.
    pub fn question_word_count(&self) -> usize {
        let Some(first) = self.questions.front() else {
            return 0;
        };
        let offered = first
            .question
            .check
            .as_ref()
            .map_or(0, |check| check.words.len());
        match self.question_words {
            Some((id, count)) if id == first.id => count.min(offered),
            _ => offered,
        }
    }

    /// Takes one word off the beginning the question `id` offers; at least
    /// one stays. Nothing happens if another question stands, or if this
    /// one has only just come up. What an answer would allow is another
    /// thing after it, and the buttons move: answers wait again.
    fn shorten_question_words(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let count = self.question_word_count();
        let Some(first) = self.questions.front_mut() else {
            return;
        };
        // From `since`, not `unchanged`: word after word can go quickly.
        let seen = first
            .since
            .is_some_and(|since| now.saturating_duration_since(since) >= ANSWER_REST);
        if first.id == id && seen && count > 1 {
            first.unchanged = Some(now);
            self.question_words = Some((id, count - 1));
            self.draw_when_answers_count(window, cx);
            cx.notify();
        }
    }

    /// The words of the beginning the standing question offers a permission
    /// for, as far as the user kept them; empty where it offers none.
    fn question_beginning(&self) -> String {
        let Some(first) = self.questions.front() else {
            return String::new();
        };
        let words = self.question_word_count();
        if first.answer.offer() != Offer::Command || words == 0 {
            return String::new();
        }
        first
            .question
            .check
            .as_ref()
            .map(|check| check.words[..words.min(check.words.len())].join(" "))
            .unwrap_or_default()
    }

    /// What the window asks the user right now, in words, with what stands
    /// in a frame behind its label; `None` if it asks nothing.
    pub fn question(&self) -> Option<String> {
        let parts = self.question_parts()?;
        let said: Vec<String> = parts
            .into_iter()
            .map(|part| match part {
                Part::Words(words) => words,
                Part::Framed { label, text } => format!("{label} {text}"),
            })
            .collect();
        Some(said.join(" "))
    }

    /// The question in its parts, in the order they are read: Mimir's words,
    /// then in frames what the client wants to run, type or open, the
    /// beginning a permission would be for, and last the line at the
    /// cursor, which a program or a host wrote.
    fn question_parts(&self) -> Option<Vec<Part>> {
        let first = self.questions.front()?;
        // A held call of an agent is no call of a client: its own words.
        if let Some(held) = &first.held {
            return Some(self.held_parts(first, held));
        }
        // The client chose its name: data, however the gate cleaned it.
        let name = as_asked(&first.question.client.name);
        let client = match first.question.client.role {
            Role::Mcp => t!("question.client_mcp", name = name),
            Role::BuiltIn => t!("question.client_built_in", name = name),
            Role::Voice => t!("question.client_voice", name = name),
            Role::Test => t!("question.client_test", name = name),
        };
        let tool = &first.question.tool;
        let pane = tool.pane().map(|pane| pane.to_string()).unwrap_or_default();
        let mut text = match tool {
            Tool::SendEnter { .. } => {
                t!("question.enter", client = client, pane = pane).into_owned()
            }
            Tool::SendKey { key, .. } => t!(
                "question.key",
                client = client,
                pane = pane,
                key = key.name()
            )
            .into_owned(),
            Tool::ClosePane { .. } => {
                t!("question.close", client = client, pane = pane).into_owned()
            }
            // The pane by its number and the name it has, and the new name
            // as it will stand: cleaned by the gate, shown as data.
            Tool::NamePane { pane: number, name } => {
                let old = self.pane_name(PaneId(*number)).map(as_asked);
                let mut text = match old {
                    Some(old) => {
                        t!(
                            "question.name_pane_named",
                            client = client,
                            pane = pane,
                            old = old
                        )
                    }
                    None => t!("question.name_pane", client = client, pane = pane),
                }
                .into_owned();
                text.push(' ');
                if name.is_empty() {
                    text.push_str(&t!("question.name_pane_remove"));
                } else {
                    text.push_str(&t!("question.name_pane_new", name = as_asked(name)));
                }
                text
            }
            // The folder by the name it has now, and the new name as it
            // will stand: both shown as data.
            Tool::RenameFolder { folder, name } => {
                let old = self
                    .folders
                    .iter()
                    .find(|known| known.id == *folder)
                    .map(|known| as_asked(&known.name))
                    .unwrap_or_default();
                t!(
                    "question.rename_folder",
                    client = client,
                    old = old,
                    name = as_asked(name)
                )
                .into_owned()
            }
            Tool::ConnectProfile { profile, name } => {
                // By what the user calls the profile. One that is not
                // there has no name: the call is refused when it is
                // carried out.
                let label = as_asked(&self.profile_name(profile));
                let mut text =
                    t!("question.connect", client = client, profile = label).into_owned();
                // The name the new pane will carry, as the gate cleaned it:
                // the one question these tools ask is also the one about
                // the name.
                if let Some(name) = name {
                    text.push(' ');
                    text.push_str(&t!("question.new_pane_name", name = as_asked(name)));
                }
                text
            }
            Tool::OpenHostSession {
                profile,
                session: named,
                name,
            } => {
                // A host may have named it: data.
                let session = as_asked(named);
                // A session of this machine is no host's: the question says
                // so, and nothing of ssh.
                let mut text = if profile == THIS_MACHINE {
                    t!(
                        "question.open_local_session",
                        client = client,
                        session = session
                    )
                    .into_owned()
                } else {
                    t!(
                        "question.open_session",
                        client = client,
                        session = session,
                        profile = as_asked(&self.profile_name(profile))
                    )
                    .into_owned()
                };
                if let Some(name) = name {
                    // A session may carry a name from an earlier run. The
                    // pane keeps it: a new name in its place would be a
                    // renaming, and that is `name_pane`'s, asked on its
                    // own. The question says so.
                    text.push(' ');
                    match self.kept_session_name(profile, named) {
                        Some(old) if old != *name => text.push_str(&t!(
                            "question.new_pane_name_kept",
                            name = as_asked(name),
                            old = as_asked(&old)
                        )),
                        _ => text.push_str(&t!("question.new_pane_name", name = as_asked(name))),
                    }
                }
                text
            }
            // Where it listens, where it leads, and on which host: the port
            // here, the host and port there as the gate let them through.
            Tool::AddForward {
                profile,
                local_port,
                remote_host,
                remote_port,
            } => {
                let host = remote_host
                    .as_deref()
                    .unwrap_or(mimir_proto::FORWARD_DEFAULT_HOST);
                let target = as_asked(&format!("{host}:{remote_port}"));
                let mut text = t!(
                    "question.add_forward",
                    client = client,
                    local = local_port,
                    target = target,
                    profile = as_asked(&self.profile_name(profile))
                )
                .into_owned();
                text.push(' ');
                text.push_str(&t!("question.add_forward_warning"));
                text
            }
            // A forward the client did not open itself: the user's, or
            // another client's.
            Tool::RemoveForward {
                profile,
                local_port,
            } => t!(
                "question.remove_forward",
                client = client,
                local = local_port,
                profile = as_asked(&self.profile_name(profile))
            )
            .into_owned(),
            Tool::EndHostSession { profile, session } if profile == THIS_MACHINE => t!(
                "question.end_local_session",
                client = client,
                session = as_asked(session)
            )
            .into_owned(),
            Tool::EndHostSession { profile, session } => t!(
                "question.end_session",
                client = client,
                session = as_asked(session),
                profile = as_asked(&self.profile_name(profile))
            )
            .into_owned(),
            // The address, the command and the text themselves stand in
            // frames behind Mimir's words (below).
            Tool::OpenLink { .. } => t!("question.open_link", client = client).into_owned(),
            Tool::RunCommand { command, .. } => t!(
                "question.run",
                client = client,
                pane = pane,
                size = size_words(command)
            )
            .into_owned(),
            Tool::WriteText { text, .. } => t!(
                "question.keys",
                client = client,
                pane = pane,
                size = size_words(text)
            )
            .into_owned(),
            other => t!(
                "question.other",
                client = client,
                pane = pane,
                tool = other.name()
            )
            .into_owned(),
        };
        let warning = first.question.check.as_ref().map(danger_words);
        if let Some(warning) = warning.filter(|warning| !warning.is_empty()) {
            text.push(' ');
            text.push_str(&warning);
        }
        // Text or a key of level 3 is asked only where the pane is not
        // proven to wait for it, or where the key does more than move or
        // edit: the question says why it asks at all.
        let acts = matches!(tool, Tool::SendKey { key, .. } if !key.is_inert_at_a_prompt());
        if mimir_core::access::types_into_pane(tool) {
            text.push(' ');
            text.push_str(&if acts {
                t!("question.tab_acts")
            } else {
                t!("question.not_at_prompt")
            });
        }
        // Why nothing that lasts is offered, and what would change it: said
        // before the user looks for the answer that is not there.
        if let Some(once) = &first.question.once {
            text.push(' ');
            text.push_str(&super::why_once::words(once));
        }
        // Said where the answer is offered: what "for this pane" is.
        let offer = first.answer.offer();
        if let Some(words) = super::why_once::no_always(offer, self.rules_are_kept()) {
            text.push(' ');
            text.push_str(&words);
        }
        if matches!(offer, Offer::Tool | Offer::Pane | Offer::Command) {
            text.push(' ');
            text.push_str(&t!("question.pane_note"));
        }
        if let (Offer::Pane, Tool::SendKey { key, .. }) = (offer, tool) {
            text.push(' ');
            text.push_str(&t!("question.key_note", key = key.name()));
        }
        let waiting = self.questions.len() - 1;
        if waiting > 0 {
            text.push(' ');
            text.push_str(&t!("question.more", count = waiting));
        }
        // Mimir's words are all said. What follows can be long and say
        // anything; each stands in a frame of its own, whole.
        let mut parts = vec![Part::Words(text)];
        let whole = match tool {
            Tool::RunCommand { command, .. } => Some((t!("question.whole_command"), command)),
            Tool::WriteText { text, .. } => Some((t!("question.whole_text"), text)),
            Tool::OpenLink { url } => Some((t!("question.whole_address"), url)),
            _ => None,
        };
        parts.extend(whole.map(|(label, text)| Part::Framed {
            label: label.into_owned(),
            text: visible_text(text),
        }));
        // The beginning a permission would be for is said here, in the text
        // that scrolls, and not on the buttons: a long beginning on a
        // button could leave the question no room.
        let beginning = self.question_beginning();
        if !beginning.is_empty() {
            parts.push(Part::Framed {
                label: t!("question.beginning").into_owned(),
                text: visible_text(&beginning),
            });
        }
        // Behind what the client wants: a program or a host that prints a
        // long line there cannot push the command out of sight.
        let line = first.question.check.as_ref();
        if let Some(line) = line.and_then(|check| check.shown.as_deref()) {
            parts.push(Part::Framed {
                label: t!("question.shown").into_owned(),
                text: visible_text(line),
            });
        }
        Some(parts)
    }

    /// The question about a held call of an agent in its parts: Mimir's
    /// words first (the pane, the tool, the rule, who may answer, what no
    /// answer means), then the command or path itself, whole, in a frame
    /// of its own: an agent wrote it.
    fn held_parts(&self, first: &Question, held: &HeldWords) -> Vec<Part> {
        let tool = &first.question.tool;
        let pane = tool.pane().map(|pane| pane.to_string()).unwrap_or_default();
        let (tool_name, rule) = (as_asked(&held.tool), as_asked(&held.rule));
        // Where the terminal asks as well nothing is held: only that question
        // is in its place here.
        let in_terminal = held.terminal || held.by_hand;
        let mut text = if in_terminal {
            t!(
                "question.held_asked",
                pane = pane,
                tool = tool_name,
                rule = rule
            )
        } else {
            t!("question.held", pane = pane, tool = tool_name, rule = rule)
        }
        .into_owned();
        text.push(' ');
        // Isolated since the question came: the core keeps it for the user
        // from that moment, and the window says so at once.
        let isolated = tool
            .pane()
            .is_some_and(|pane| self.isolated.contains(&PaneId(pane)));
        text.push_str(&if held.only_user || isolated {
            t!("question.held_only_user")
        } else {
            t!("question.held_clients_too")
        });
        if !in_terminal {
            text.push(' ');
            text.push_str(&t!("question.held_no_answer"));
        }
        // The same question stands in the terminal: what an answer here
        // does there, or that it has to be answered there by hand.
        if held.by_hand {
            text.push(' ');
            text.push_str(&t!("question.held_by_hand"));
        } else if held.terminal {
            text.push(' ');
            text.push_str(&t!("question.held_terminal"));
        }
        if held.cut {
            text.push(' ');
            text.push_str(&t!("question.held_cut"));
        }
        let waiting = self.questions.len() - 1;
        if waiting > 0 {
            text.push(' ');
            text.push_str(&t!("question.more", count = waiting));
        }
        // Everything a yes covers stands in the question (finding M3 of the
        // review of `w-ask`): the fields nobody sees by their names, which
        // are words of letters, digits and `_` and shown as asked all the
        // same, and where the call runs.
        if !held.more.is_empty() {
            let names: Vec<String> = held.more.iter().map(|name| as_asked(name)).collect();
            text.push(' ');
            text.push_str(&t!("question.held_more", fields = names.join(", ")));
        }
        let mut parts = vec![Part::Words(text)];
        if let Tool::RunCommand { command, .. } = tool {
            parts.push(Part::Framed {
                label: t!("question.held_whole").into_owned(),
                text: visible_text(command),
            });
        }
        match &held.directory {
            Some(directory) => parts.push(Part::Framed {
                label: t!("question.held_directory").into_owned(),
                text: visible_text(directory),
            }),
            None => parts.push(Part::Words(
                t!("question.held_directory_unknown").into_owned(),
            )),
        }
        parts
    }

    /// Whether a rule can be kept with its seal right now: not while the
    /// vault is locked.
    fn rules_are_kept(&self) -> bool {
        let seals = self.ai_state.seals;
        !seals.is_some_and(mimir_core::seal::SealState::waits_for_vault)
    }

    /// Answers the question `id`. Only a click on one of its answers or the
    /// key for one of them gets here: the question never takes the keyboard,
    /// so nothing typed for a program can answer it.
    ///
    /// The answer is for the question the user saw. If that one is gone, or
    /// another stands at the front, nothing happens; and neither if it has
    /// stood for less than [`ANSWER_REST`]. A yes counts only once the end
    /// of the text was in view; a no never waits for that.
    pub fn answer_question(
        &mut self,
        id: u64,
        verdict: Verdict,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.answer_question_by(id, verdict, None, window, cx);
    }

    /// The same, with the way the answer came: the key chord or a press of
    /// the pointer on the button. The gate writes it into the audit entry
    /// of the call (`mimir_core::access::AnswerWay`): Mimir cannot tell a
    /// key or a click a program of the desktop made from the user's own,
    /// so the log says at least how the yes arrived. `None` where the
    /// caller does not know (a test that answers without either).
    fn answer_question_by(
        &mut self,
        id: u64,
        verdict: Verdict,
        way: Option<AnswerWay>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A key or a click got here: the user is at this window, whatever
        // the desktop says of it. Where it never says that the window is
        // the active one, the first try starts the time, and the question
        // can be answered after it.
        self.begin_front(window, cx);
        let now = cx.background_executor().now();
        let counts = self.questions.front().is_some_and(|first| {
            first.id == id
                // A hidden question answers nothing, whatever asks.
                && !first.hidden
                && match verdict {
                    Verdict::Refuse => first.takes_answers(now),
                    _ => first.takes_yes(now),
                }
        });
        if !counts {
            return;
        }
        self.question_words = None;
        if let Some(question) = self.questions.pop_front() {
            if let Some(way) = way {
                question.shown.answered_by(way);
            }
            question.answer.send(verdict);
            // The next one comes to the front.
            self.show_front(window, cx);
            cx.notify();
        }
    }

    /// The keys answer the question that was drawn last: the one the user
    /// can have read. While the end of its text was not in view, the key for
    /// "yes" goes on in the text instead.
    pub(super) fn allow_ai(&mut self, _: &AllowAi, window: &mut Window, cx: &mut Context<Self>) {
        // While the bar stands that asks before an isolation is lifted,
        // the keys answer nothing: a yes meant for one bar must not land
        // on the other (`confirm_lift`; finding GF-M1). The same for the bar
        // of a settings preset (`presets`).
        if self.lift_asked().is_some() || self.preset_question().is_some() {
            return;
        }
        if let Some(id) = self.question_drawn.get() {
            if !self.read_on(id, window, cx) {
                self.answer_question_by(id, Verdict::Once, Some(AnswerWay::Key), window, cx);
            }
        }
    }

    /// Goes on by what the bar shows of the text of the question `id`, less
    /// a line to read on from, so that the question can be read and allowed
    /// without a pointer. `true` if the key press was for that.
    ///
    /// A key held down must not run through the text and then say yes: a
    /// yes rests after the last page, and a press while it rests starts the
    /// rest anew.
    fn read_on(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let now = cx.background_executor().now();
        let Some(first) = self.questions.front_mut().filter(|first| first.id == id) else {
            return false;
        };
        let reach = first.reach.get();
        if reach.end_seen {
            let rests = first
                .read_on
                .is_some_and(|last| now.saturating_duration_since(last) < ANSWER_REST);
            if rests {
                first.read_on = Some(now);
                self.draw_when_answers_count(window, cx);
            }
            return rests;
        }
        // Not laid out yet: how long the text is nobody knows.
        if !reach.long {
            return false;
        }
        let line = theme::m(theme::PROSE_LINE).to_pixels(window.rem_size());
        let page = (first.scroll.bounds().size.height - line).max(line);
        let offset = first.scroll.offset();
        // The element keeps it within what there is to scroll.
        first.scroll.set_offset(point(offset.x, offset.y - page));
        first.read_on = Some(now);
        // The user is at this window, as with an answer.
        self.begin_front(window, cx);
        self.draw_when_answers_count(window, cx);
        cx.notify();
        true
    }

    pub(super) fn refuse_ai(&mut self, _: &RefuseAi, window: &mut Window, cx: &mut Context<Self>) {
        if self.lift_asked().is_some() || self.preset_question().is_some() {
            return;
        }
        if let Some(id) = self.question_drawn.get() {
            self.answer_question_by(id, Verdict::Refuse, Some(AnswerWay::Key), window, cx);
        }
    }

    /// The row in the place of the bar while every question that is left is
    /// hidden: how many wait, and the one control that brings
    /// them back. Fixed words only.
    fn hidden_row(&self, cx: &mut Context<Self>) -> Div {
        let count = self.hidden_questions();
        let show = div()
            .id("ai-question-show")
            .debug_selector(|| "ai-question-show".into())
            .flex_none()
            .px(theme::m(theme::PAD))
            .border_1()
            .border_color(rgb(theme::LINE))
            .hover(|style| style.bg(rgb(theme::LINE)))
            .child(t!("question.show").into_owned())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.show_hidden_questions(window, cx)),
            );
        div()
            .debug_selector(|| "ai-question-hidden".into())
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap(theme::m(theme::PAD))
            .px(theme::m(theme::PAD))
            .py(theme::m(theme::PAD_SMALL))
            .border_t_1()
            .border_color(rgb(theme::LINE))
            .bg(rgb(theme::SURFACE_RAISED))
            .text_color(rgb(theme::TEXT))
            .font_family(theme::PROSE_FONT)
            .text_size(theme::m(theme::PROSE_SIZE))
            .line_height(theme::m(theme::PROSE_LINE))
            // The words give way in a narrow window, the control never.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(t!("question.hidden", count = count).into_owned()),
            )
            .child(show)
    }

    /// The bar with the question and its answers.
    ///
    /// The user has to be able to read the whole question before a yes, in
    /// any window and at any text size: the text stands above the answers,
    /// which wrap into further rows; the bar is at most
    /// [`question_room`] high, and the text scrolls in it to
    /// its last character. The answers get no more room than leaves
    /// [`QUESTION_LINES`] lines to the text, and scroll themselves beyond
    /// that. The buttons carry fixed words only: what a client brings into
    /// the question is in the text.
    ///
    /// No yes counts before the last character of the text was in view
    /// ([`Question::takes_yes`]). Until then the button for it says what is
    /// missing, in the place where the yes will stand.
    pub(super) fn question_bar(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        // Only hidden questions are left: a row says how many, and brings
        // them back. No key answers anything while it stands.
        if self.questions.front().is_some_and(|first| first.hidden) {
            self.question_drawn.set(None);
            return Some(self.hidden_row(cx));
        }
        self.question_drawn
            .set(self.questions.front().map(|first| first.id));
        let parts = self.question_parts()?;
        let first = self.questions.front()?;
        let id = first.id;
        let left = self.question_left(cx);
        let now = cx.background_executor().now();
        // Pale until an answer counts; the yes later than the no.
        let pale_until = |counts: bool| {
            if counts {
                theme::TEXT
            } else {
                theme::TEXT_FAINT
            }
        };
        let no_color = pale_until(first.takes_answers(now));
        let yes_color = pale_until(first.takes_yes(now));
        let answer = |name: &'static str, label: String, color: u32| {
            div()
                .id(name)
                .debug_selector(move || name.into())
                .flex_none()
                .max_w_full()
                .px(theme::m(theme::PAD))
                .border_1()
                .border_color(rgb(theme::LINE))
                .text_color(rgb(color))
                .hover(|style| style.bg(rgb(theme::SURFACE_RAISED)))
                // An empty label would take a line of its own.
                .children((!label.is_empty()).then_some(label))
        };
        // Only the answers the question offers have a button. The
        // question never takes the keyboard: a click or Ctrl+Shift+Y (once)
        // and Ctrl+Shift+N (no) answer it. Each button is for the question
        // it was drawn for and no other.
        let offer = first.answer.offer();
        let button = |name: &'static str, label: String, verdict: Verdict| {
            let color = if verdict == Verdict::Refuse {
                no_color
            } else {
                yes_color
            };
            answer(name, label, color).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.answer_question_by(id, verdict, Some(AnswerWay::Click), window, cx)
                }),
            )
        };
        let refuse = button(
            "ai-question-refuse",
            t!("question.refuse").into_owned(),
            Verdict::Refuse,
        );
        // Every question can be closed: it is hidden, nothing is answered,
        // and it stays within reach (`hide_question`).
        let close = answer(
            "ai-question-close",
            t!("question.hide").into_owned(),
            theme::TEXT,
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| this.hide_question(id, window, cx)),
        );
        // Why the yes is not possible yet stands where the yes will be. Its
        // words keep their room afterwards, not to be seen: no button moves
        // under the pointer when the end of the text comes into view.
        let reach = first.reach.get();
        let allow = if reach.long {
            let read_on = div()
                .debug_selector(|| "ai-question-read-on".into())
                .text_color(rgb(theme::TEXT_MUTED))
                .child(t!("question.read_on").into_owned())
                .when(reach.end_seen, |words| words.invisible());
            let words = reach.end_seen.then(|| {
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(t!("question.allow").into_owned())
            });
            button("ai-question-allow", String::new(), Verdict::Once)
                .relative()
                .child(read_on)
                .children(words)
        } else {
            button(
                "ai-question-allow",
                t!("question.allow").into_owned(),
                Verdict::Once,
            )
        };
        let for_pane = offer.offers(Verdict::ForPane).then(|| {
            button(
                "ai-question-pane",
                t!("question.allow_pane").into_owned(),
                Verdict::ForPane,
            )
        });
        // A simple command: the beginning the permission is for, which a
        // click shortens by a word. The text of the question names it.
        let words = self.question_word_count();
        let command_pane = (offer == Offer::Command && words > 0).then(|| {
            button(
                "ai-question-pane",
                t!("question.allow_command_pane").into_owned(),
                Verdict::CommandForPane(words),
            )
        });
        // While the vault is locked no rule can be kept with its seal: "always"
        // is not offered then (`docs/SPEC.md`, "Siegel über Einträge").
        let rules_kept = self.rules_are_kept();
        let command_always = (offer == Offer::Command && words > 0 && rules_kept).then(|| {
            button(
                "ai-question-always",
                t!("question.allow_command_always").into_owned(),
                Verdict::CommandAlways(words),
            )
        });
        // Into a set of approvals that is on in this pane, one action each
        // (`docs/SPEC.md`, "Freigabe-Sets"). The gate names none while no
        // right can be kept.
        let into_sets: Vec<_> = first
            .question
            .check
            .iter()
            .filter(|_| offer == Offer::Command && words > 0 && rules_kept)
            .flat_map(|check| check.sets.iter().enumerate())
            .map(|(set, offered)| {
                // The user chose the name once: data all the same.
                let label = t!("question.allow_command_set", set = as_asked(&offered.name));
                let into = button(
                    "ai-question-set",
                    label.into_owned(),
                    Verdict::CommandIntoSet { words, set },
                );
                // An id of its own for each: they stand side by side.
                div()
                    .id(("ai-question-into-set", set))
                    .flex_none()
                    .max_w_full()
                    .child(into)
            })
            .collect();
        let shorten = (offer == Offer::Command && words > 1).then(|| {
            answer(
                "ai-question-shorten",
                t!("question.shorten").into_owned(),
                no_color,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| this.shorten_question_words(id, window, cx)),
            )
        });
        let always = (offer.offers(Verdict::Always) && rules_kept).then(|| {
            let label = if offer == Offer::Host {
                t!("question.allow_host")
            } else {
                t!("question.allow_always")
            };
            button("ai-question-always", label.into_owned(), Verdict::Always)
        });
        // The heights, from the size of the window and the text size, at
        // every frame: the bar, and what of it the answers may have.
        let rem = window.rem_size();
        let room = question_room(window);
        let kept_for_text = theme::m(theme::PROSE_LINE * QUESTION_LINES).to_pixels(rem);
        // Padding above and below, the gap between text and answers, and
        // the line along the top.
        let frame = theme::m(theme::PAD_SMALL * 3.).to_pixels(rem) + px(1.);
        let answers_room = (room - kept_for_text - frame).max(px(0.));
        // Each question has its own place to scroll: a new one starts at its
        // beginning.
        let question = div()
            .id(("ai-question-text", id))
            .debug_selector(|| "ai-question-text".into())
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&first.scroll)
            .child(
                div()
                    .debug_selector(|| "ai-question-words".into())
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(theme::m(theme::PAD_SMALL))
                    .children(parts.into_iter().enumerate().map(question_part)),
            );
        // Once the text is laid out in this frame: whether its end is in
        // view. The first frame in which it is draws the bar once more.
        let (scroll, seen) = (first.scroll.clone(), first.reach.clone());
        let this = cx.entity().downgrade();
        let measure = canvas(
            move |_, window, cx| {
                let before = seen.get();
                let after = before.after(scroll.max_offset().y, -scroll.offset().y);
                if after != before {
                    seen.set(after);
                    window.defer(cx, move |_, cx| {
                        let _ = this.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0();
        // How long the user has left, beside the answers: fixed words and
        // a number, by the window's clock.
        let time = left.map(|left| {
            div()
                .debug_selector(|| "ai-question-time".into())
                .flex_none()
                .mr_auto()
                .text_color(rgb(theme::TEXT_FAINT))
                .child(time_left_text(left))
        });
        let answers = div()
            .id(("ai-question-answers", id))
            .debug_selector(|| "ai-question-answers".into())
            .flex_shrink_0()
            .max_h(answers_room)
            .overflow_y_scroll()
            .flex()
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap(theme::m(theme::PAD_SMALL))
            .children(time)
            .child(refuse)
            .children(always)
            .children(for_pane)
            .children(shorten)
            .children(command_always)
            .children(into_sets)
            .children(command_pane)
            .child(allow);
        Some(
            div()
                .debug_selector(|| "ai-question".into())
                // A click in the bar leaves the keyboard where the user has
                // it: in the pane they type into.
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .flex_shrink_0()
                .max_h(room)
                .flex()
                .flex_col()
                .gap(theme::m(theme::PAD_SMALL))
                .px(theme::m(theme::PAD))
                .py(theme::m(theme::PAD_SMALL))
                .border_t_1()
                .border_color(rgb(theme::LINE))
                .bg(rgb(theme::SURFACE_RAISED))
                .text_color(rgb(theme::TEXT))
                .font_family(theme::PROSE_FONT)
                .text_size(theme::m(theme::PROSE_SIZE))
                .line_height(theme::m(theme::PROSE_LINE))
                // The control that hides it stands where every message has
                // its own, and takes no room from the answers.
                .child(
                    div()
                        .min_h_0()
                        .flex_shrink(1.)
                        .flex()
                        .gap(theme::m(theme::PAD_SMALL))
                        .child(question)
                        .child(close.self_start()),
                )
                .child(answers)
                // Behind the text: it is measured when the text is.
                .child(measure),
        )
    }

    /// Beside which pane one opens that a client asked for without saying
    /// where, if the pane with the keyboard is isolated: the last one of
    /// the split a client may know. A client neither takes room from an
    /// isolated pane nor finds out by the panes around the new one where it
    /// stands. `None` where the pane with the keyboard is not isolated, or
    /// there is no other.
    pub(super) fn beside_for_client(&self) -> Option<PaneId> {
        self.active
            .filter(|active| self.isolated.contains(active))?;
        self.tree
            .panes()
            .into_iter()
            .rfind(|pane| !self.isolated.contains(pane))
    }

    /// The panes in the order of the sidebar, each with what a client may
    /// know of it. Title and host come from programs and profiles, the name
    /// from the user: data. The agent and its state follow the one rule of
    /// the core ([`Workspace::told_agents`]); whether the pane is held in
    /// tmux is what the tag "tx" says; the folder is named by its id. An
    /// isolated pane is handed on with its number alone
    /// ([`Workspace::kept_from_the_gate`]): the gate leaves it out and only
    /// counts it, and should it ever not, there is nothing to tell (finding
    /// I6 of the audit of the isolation). The title is the one a client may
    /// be told ([`Workspace::told_title`]).
    fn pane_infos(&self) -> Vec<PaneInfo> {
        let told = self.told_agents();
        self.panes_by_host()
            .into_iter()
            .flat_map(|(host, panes)| panes.into_iter().map(move |pane| (host.clone(), pane)))
            .map(|(host, pane)| {
                let open = !self.isolated.contains(&pane);
                if !open {
                    return Self::kept_from_the_gate(pane);
                }
                PaneInfo {
                    pane: pane.0,
                    title: self.told_title(pane).unwrap_or_default(),
                    host,
                    active: self.active == Some(pane),
                    minimized: self.is_minimized(pane),
                    zoomed: self.zoomed == Some(pane),
                    name: self.told_name(pane),
                    agent: told.get(&pane.0).filter(|_| open).cloned(),
                    tmux: open && self.can_detach(pane),
                    folder: self.told_folder(pane).filter(|_| open),
                    // The core says it, from its own switch.
                    simple_commands_unasked: false,
                }
            })
            .collect()
    }

    /// The id of the folder a pane is in, as a client is told it: only of
    /// a folder that `list_folders` tells (one whose name is one the field
    /// for names leaves).
    fn told_folder(&self, pane: PaneId) -> Option<String> {
        let id = self.pane_folder.get(&pane)?;
        self.folders
            .iter()
            .find(|folder| folder.id == *id)
            .filter(|folder| pane_names::normalized(&folder.name) == Ok(Some(folder.name.clone())))
            .map(|folder| folder.id.clone())
    }

    /// The folders in their order, each with the panes in it a client may
    /// know of: never an isolated one. A folder whose name is not one the
    /// field for names leaves (it can only come from a changed file) is
    /// not told.
    fn folder_infos(&self) -> Vec<FolderInfo> {
        let (folders, _) = self.panes_by_folder_and_host();
        folders
            .into_iter()
            .filter(|(folder, _)| {
                pane_names::normalized(&folder.name) == Ok(Some(folder.name.clone()))
            })
            .map(|(folder, panes)| FolderInfo {
                folder: folder.id,
                name: folder.name,
                panes: panes
                    .into_iter()
                    .filter(|pane| !self.isolated.contains(pane))
                    .map(|pane| pane.0)
                    .collect(),
            })
            .collect()
    }

    /// The name the user gave a pane, as a client is told it: only a name
    /// as the field for names leaves it. A name that is not one (it can
    /// only come from a file that was changed) is not told at all.
    fn told_name(&self, pane: PaneId) -> Option<String> {
        let name = self.pane_name(pane)?;
        let sound = pane_names::normalized(name) == Ok(Some(name.to_owned()));
        sound.then(|| name.to_owned())
    }

    /// The name a session on a host carries from an earlier run, if the
    /// names are kept and it has one.
    fn kept_session_name(&self, profile: &str, session: &str) -> Option<String> {
        let names = self.pane_names.as_ref()?;
        // A session of this machine is kept by its name alone.
        if profile == THIS_MACHINE {
            return names.name(&SessionKey::local(session));
        }
        names.name(&SessionKey::host(profile, session))
    }

    /// The answer to a call that opens a pane (`open_pane`,
    /// `connect_profile`, `open_host_session`): it first gives the new pane
    /// the name the call asked for, once the pane stands and before the
    /// client hears its number. Without a name it is the answer itself. The
    /// gate has cleaned the name; the window takes only one the field for
    /// names would leave as it is. An isolated pane gets none: its number
    /// does not reach the client either.
    fn naming_new_pane(
        &self,
        name: Option<String>,
        reply: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Answer {
        let Some(name) = name.and_then(|name| pane_names::normalized(&name).ok().flatten()) else {
            return reply;
        };
        let (opened, answered) = oneshot::channel();
        cx.spawn_in(window, async move |this, cx| {
            let answer = answered
                .await
                .unwrap_or_else(|_| Err(refusal(RefusalCode::Busy, "The pane was not opened.")));
            if let Ok(Carried::Opened { pane }) = &answer {
                let pane = PaneId(*pane);
                let _ = this.update(cx, |this, cx| {
                    if !this.isolated.contains(&pane) {
                        this.name_new_pane(pane, name, cx);
                    }
                });
            }
            let _ = reply.send(answer);
        })
        .detach();
        opened
    }

    fn carry_out(
        &mut self,
        tool: Tool,
        reply: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The pane a tool touches has to be there and must not be
        // isolated: checked here too, with the answer the gate gives.
        // So is the second pane of `move_pane`.
        for pane in tool
            .pane()
            .into_iter()
            .chain(tool.second_pane())
            .map(PaneId)
        {
            if !self.panes.contains_key(&pane) || self.isolated.contains(&pane) {
                let _ = reply.send(Err(refusal(RefusalCode::UnknownPane, UNKNOWN_PANE)));
                return;
            }
        }
        // The host of a server is the user's alone: checked here too, with
        // the answer the gate gives (`docs/SPEC.md`, "Wofür ein Profil
        // ist").
        let profile = match &tool {
            Tool::ConnectProfile { profile, .. }
            | Tool::ListHostSessions { profile }
            | Tool::OpenHostSession { profile, .. }
            | Tool::EndHostSession { profile, .. }
            | Tool::ListAgentSessions { profile }
            | Tool::ResumeAgentSession { profile, .. }
            | Tool::AddForward { profile, .. }
            | Tool::RemoveForward { profile, .. } => Some(profile.as_str()),
            _ => None,
        };
        if profile.is_some_and(|profile| self.is_server_profile(profile)) {
            let _ = reply.send(Err(refusal(
                RefusalCode::Barred,
                mimir_core::access::SERVER_PROFILE,
            )));
            return;
        }
        // A folder that holds an isolated pane is not a client's to
        // arrange: as a folder that is not there (`arrange`).
        if self.arranges_a_folder_kept_from_clients(&tool) {
            let _ = reply.send(Err(refusal(RefusalCode::Invalid, NO_FOLDER)));
            return;
        }
        match tool {
            Tool::ListPanes {} => {
                let _ = reply.send(Err(refusal(
                    RefusalCode::Invalid,
                    "The list of panes is not for the window to carry out.",
                )));
            }
            // The gate waits itself, on the agents the window pushes.
            Tool::WaitFor { .. } => {
                let _ = reply.send(Err(refusal(
                    RefusalCode::Invalid,
                    "A wait is not for the window to carry out.",
                )));
            }
            // The gate knows the levels; nothing of the window goes into it.
            Tool::CurrentAccess {} => {
                let _ = reply.send(Err(refusal(
                    RefusalCode::Invalid,
                    "What a client may do is not for the window to carry out.",
                )));
            }
            // The gate keeps the switches and permissions itself, and knows
            // which panes are kept from clients.
            Tool::ListPaneRights {} => {
                let _ = reply.send(Err(refusal(
                    RefusalCode::Invalid,
                    "What a client may do in a pane is not for the window to carry out.",
                )));
            }
            // It lives in the gate, which ends it itself.
            Tool::EndAutoMode { .. } => {
                let _ = reply.send(Err(refusal(
                    RefusalCode::Invalid,
                    "Auto mode of a pane is not for the window to end.",
                )));
            }
            // The book of the held calls is the core's, and the gate asks
            // the core itself.
            Tool::HeldCall { .. } => {
                let _ = reply.send(Err(refusal(
                    RefusalCode::Invalid,
                    "A held call is not for the window to carry out.",
                )));
            }
            // The pane comes into view and is marked; the keyboard stays
            // where the user has it (`users_place`).
            Tool::FocusPane { pane: number } => {
                let pane = PaneId(number);
                if self.is_minimized(pane) {
                    self.restore(pane, window, cx);
                }
                self.point_out(pane, cx);
                self.note = Some(t!("notice.ai_pointed", pane = number).into_owned());
                let _ = reply.send(Ok(Carried::Changed(Change::Focused { pane: number })));
            }
            Tool::MinimizePane { pane: number } => {
                let pane = PaneId(number);
                // A pane that is minimised already stays so: nothing changed.
                let change = if self.is_minimized(pane) {
                    Change::Nothing {}
                } else {
                    self.minimize(pane, window, cx);
                    self.note = Some(t!("notice.ai_minimized", pane = number).into_owned());
                    Change::Minimized { pane: number }
                };
                let _ = reply.send(Ok(Carried::Changed(change)));
            }
            Tool::RestorePane { pane: number } => {
                let pane = PaneId(number);
                let change = if self.is_minimized(pane) {
                    self.restore(pane, window, cx);
                    self.point_out(pane, cx);
                    self.note = Some(t!("notice.ai_restored", pane = number).into_owned());
                    Change::Restored { pane: number }
                } else {
                    Change::Nothing {}
                };
                let _ = reply.send(Ok(Carried::Changed(change)));
            }
            Tool::ZoomPane { pane: number } => {
                let pane = PaneId(number);
                if self.is_minimized(pane) {
                    self.restore(pane, window, cx);
                }
                self.toggle_zoom(pane, window, cx);
                let on = self.zoomed == Some(pane);
                self.point_out(pane, cx);
                self.note = Some(if on {
                    t!("notice.ai_zoomed", pane = number).into_owned()
                } else {
                    t!("notice.ai_unzoomed", pane = number).into_owned()
                });
                let _ = reply.send(Ok(Carried::Changed(Change::Zoomed { pane: number, on })));
            }
            Tool::OpenPane { beside, side, name } => {
                let edge = match side {
                    Some(Side::Below) => Edge::Bottom,
                    Some(Side::Right) | None => Edge::Right,
                };
                let placement = beside
                    .map(PaneId)
                    .or_else(|| self.beside_for_client())
                    .or(self.active)
                    .map(|pane| (pane, edge));
                let reply = self.naming_new_pane(name, reply, window, cx);
                self.note = Some(t!("notice.ai_opened_pane").into_owned());
                self.open_pane_for(placement, Some((Opener::Client, reply)), window, cx);
            }
            Tool::NamePane { pane, name } => match pane_names::normalized(&name) {
                // The user has said yes to this name, as the question showed
                // it; an empty one takes the name away.
                Ok(name) => {
                    self.note = Some(t!("notice.ai_named", pane = pane).into_owned());
                    let change = if name.is_some() {
                        Change::Named { pane }
                    } else {
                        Change::Unnamed { pane }
                    };
                    self.set_pane_name(PaneId(pane), name, cx);
                    let _ = reply.send(Ok(Carried::Changed(change)));
                }
                // The gate lets no such name through.
                Err(_) => {
                    let _ = reply.send(Err(refusal(
                        RefusalCode::Invalid,
                        "A pane name has at most 64 characters, without control or invisible \
                         characters.",
                    )));
                }
            },
            Tool::ListFolders {} => {
                let _ = reply.send(Ok(Carried::Folders(self.folder_infos())));
            }
            Tool::CreateFolder { name } => {
                // The gate has cleaned the name; the window looks once
                // more, as for a name the user types.
                match self.create_folder(&name, None, cx) {
                    Some(folder) => {
                        self.note = Some(t!("notice.ai_folder_made").into_owned());
                        let _ = reply.send(Ok(Carried::FolderCreated { folder }));
                    }
                    None => {
                        let _ = reply.send(Err(refusal(
                            RefusalCode::Invalid,
                            "A folder needs a name of at most 64 characters, without control or \
                             invisible characters, and not empty.",
                        )));
                    }
                }
            }
            Tool::MoveToFolder { pane, folder } => {
                let into = folder.is_some();
                let change = match &folder {
                    Some(folder) => Change::PutInFolder {
                        pane,
                        folder: folder.clone(),
                    },
                    None => Change::TakenOutOfFolder { pane },
                };
                if self.put_in_folder(PaneId(pane), folder, cx) {
                    self.note = Some(if into {
                        t!("notice.ai_put_in_folder", pane = pane).into_owned()
                    } else {
                        t!("notice.ai_took_out_of_folder", pane = pane).into_owned()
                    });
                    let _ = reply.send(Ok(Carried::Changed(change)));
                } else {
                    let _ = reply.send(Err(refusal(RefusalCode::Invalid, NO_FOLDER)));
                }
            }
            Tool::RemoveFolder { folder } => {
                // Never a pane: its panes stay open under their hosts.
                if self.remove_folder(&folder, cx) {
                    self.note = Some(t!("notice.ai_folder_removed").into_owned());
                    let _ = reply.send(Ok(Carried::Changed(Change::FolderRemoved { folder })));
                } else {
                    let _ = reply.send(Err(refusal(RefusalCode::Invalid, NO_FOLDER)));
                }
            }
            Tool::RenameFolder { folder, name } => {
                // The user has said yes to this name, as the question
                // showed it.
                if self.rename_folder(&folder, &name, cx) {
                    self.note = Some(t!("notice.ai_folder_renamed").into_owned());
                    let _ = reply.send(Ok(Carried::Changed(Change::FolderRenamed { folder })));
                } else {
                    let _ = reply.send(Err(refusal(RefusalCode::Invalid, NO_FOLDER)));
                }
            }
            Tool::MoveFolder { folder, up } => {
                if self.move_folder(&folder, up, cx) {
                    self.note = Some(t!("notice.ai_arranged").into_owned());
                    let _ = reply.send(Ok(Carried::Changed(Change::FolderMoved { folder, up })));
                } else {
                    let _ = reply.send(Err(refusal(RefusalCode::Invalid, NO_FOLDER)));
                }
            }
            Tool::ListProfiles {} => {
                // Which profile, and what the user calls it. Nothing of
                // how it logs in.
                let profiles = self
                    .profiles
                    .iter()
                    .map(|profile| ProfileInfo {
                        profile: profile.id.clone(),
                        name: profile.label(),
                        // What the user said it is for: fixed words.
                        purpose: profile.purpose,
                        // The gate says it, from its own read.
                        hops: 0,
                    })
                    .collect();
                let _ = reply.send(Ok(Carried::Profiles(profiles)));
            }
            Tool::ConnectProfile { profile, name } => {
                // As if the user had chosen the profile: the pane opens,
                // and what `ssh` asks is asked in it.
                let reply = self.naming_new_pane(name, reply, window, cx);
                self.connect_for(profile, Some(reply), window, cx);
            }
            // The sessions of this machine, by its word in the place of a
            // profile.
            Tool::ListHostSessions { profile } if profile == THIS_MACHINE => {
                self.local_sessions_for_client(reply, window, cx);
            }
            Tool::ListHostSessions { profile } => {
                self.sessions_for_client(profile, reply, window, cx);
            }
            Tool::OpenHostSession {
                profile,
                session,
                name,
            } => {
                // A session that carries a name keeps it (see the question).
                let name = name.filter(|_| self.kept_session_name(&profile, &session).is_none());
                let reply = self.naming_new_pane(name, reply, window, cx);
                if profile == THIS_MACHINE {
                    self.open_local_session_for_client(session, reply, window, cx);
                } else {
                    self.open_session_for_client(profile, session, reply, window, cx);
                }
            }
            Tool::EndHostSession { profile, session } if profile == THIS_MACHINE => {
                self.end_local_session_for_client(session, reply, window, cx);
            }
            Tool::EndHostSession { profile, session } => {
                self.end_session_for_client(profile, session, reply, window, cx);
            }
            Tool::ShowSidebar {} => {
                let change = self.sidebar_for_client(true, window, cx);
                self.say_arranged(&change);
                let _ = reply.send(Ok(Carried::Changed(change)));
            }
            Tool::HideSidebar {} => {
                let change = self.sidebar_for_client(false, window, cx);
                self.say_arranged(&change);
                let _ = reply.send(Ok(Carried::Changed(change)));
            }
            // The page comes forward without the keyboard; nothing of it
            // goes to the client, not even of the log.
            Tool::ShowPage { page } => {
                let change = self.show_page_for_client(page, window, cx);
                self.say_arranged(&change);
                let _ = reply.send(Ok(Carried::Changed(change)));
            }
            Tool::FoldGroup {
                folder,
                host,
                pane,
                folded,
            } => {
                let answer = self.fold_group_for_client(folder, host, pane, folded, cx);
                self.say_arranged_if(&answer);
                let _ = reply.send(answer.map(Carried::Changed));
            }
            Tool::ResizeSplit {
                pane,
                side,
                percent,
            } => {
                let answer = self.resize_split_for_client(pane, side, percent, cx);
                self.say_arranged_if(&answer);
                let _ = reply.send(answer.map(Carried::Changed));
            }
            Tool::SetWidth { part, width } => {
                let change = self.set_width_for_client(part, width, window, cx);
                self.say_arranged(&change);
                let _ = reply.send(Ok(Carried::Changed(change)));
            }
            Tool::MovePane { pane, beside, side } => {
                let answer = self.move_pane_for_client(pane, beside, side, cx);
                self.say_arranged_if(&answer);
                let _ = reply.send(answer.map(Carried::Changed));
            }
            // Earlier sessions are not for clients yet: the gate holds
            // both tools back and never hands them on (`docs/SPEC.md`,
            // "Werkzeuge für frühere Sitzungen"). Asked all the same, the
            // window carries neither out.
            Tool::ListAgentSessions { .. } | Tool::ResumeAgentSession { .. } => {
                let _ = reply.send(Err(refusal(
                    RefusalCode::Barred,
                    super::past_sessions::HELD_BACK,
                )));
            }
            Tool::ListForwards {} => self.forwards_for_client(reply, window, cx),
            Tool::AddForward {
                profile,
                local_port,
                remote_host,
                remote_port,
            } => {
                let forward = mimir_core::access::forward_of(
                    &profile,
                    local_port,
                    remote_host.as_deref(),
                    remote_port,
                );
                self.add_forward_for_client(forward, reply, window, cx);
            }
            Tool::RemoveForward {
                profile,
                local_port,
            } => self.remove_forward_for_client(profile, local_port, reply, window, cx),
            Tool::ClosePane { pane } => {
                self.note = Some(t!("notice.ai_closed", pane = pane).into_owned());
                // No neighbour gets the keyboard for it (`users_place`).
                self.close_for_client(PaneId(pane), reply, window, cx);
            }
            // The program runs on; only a pane held in a session can go so.
            Tool::DetachPane { pane } => self.detach(PaneId(pane), Some(reply), window, cx),
            Tool::ReadPane {
                pane,
                what,
                lines,
                since,
            } => self.read_for(pane, what, (lines, since), reply, window, cx),
            Tool::ReadAgent { pane } => self.agent_for(pane, reply, window, cx),
            Tool::ReadRecord { pane, limit } => self.record_for(pane, limit, reply, window, cx),
            Tool::ReadInbox {} => {
                let _ = reply.send(Ok(Carried::Inbox(self.waiting_for_client())));
            }
            Tool::ShowInbox {} => {
                // An inbox that is out already stays: nothing changed.
                let change = if self.agent_shown && self.inbox_shown {
                    Change::Nothing {}
                } else {
                    Change::InboxShown {}
                };
                self.show_inbox_for_client(cx);
                self.say_arranged(&change);
                let _ = reply.send(Ok(Carried::Changed(change)));
            }
            // The page comes forward without the keyboard; nothing of it
            // goes to the client.
            Tool::ShowTerminalOverview {} => {
                self.show_overview_for_client(OverviewView::Terminals, window, cx);
                self.say_arranged(&Change::TerminalOverviewShown {});
                let _ = reply.send(Ok(Carried::Changed(Change::TerminalOverviewShown {})));
            }
            Tool::ShowAgentOverview {} => {
                self.show_overview_for_client(OverviewView::Agents, window, cx);
                self.say_arranged(&Change::AgentOverviewShown {});
                let _ = reply.send(Ok(Carried::Changed(Change::AgentOverviewShown {})));
            }
            // The panel is for the user's own pane; another pane is
            // marked, and the user brings the panel out for it themselves.
            Tool::ShowAgentPanel { pane } => {
                let change = if self.show_agent_panel_for_client(PaneId(pane), window, cx) {
                    Change::AgentPanelShown { pane }
                } else {
                    self.note = Some(t!("notice.ai_pointed_agent", pane = pane).into_owned());
                    Change::Nothing {}
                };
                let _ = reply.send(Ok(Carried::Changed(change)));
            }
            Tool::HideAgentPanel {} => {
                // A panel that is away already stays away: nothing changed.
                let change = if self.agent_shown {
                    Change::AgentPanelHidden {}
                } else {
                    Change::Nothing {}
                };
                self.hide_agent_panel_for_client(window, cx);
                self.say_arranged(&change);
                let _ = reply.send(Ok(Carried::Changed(change)));
            }
            Tool::SetTextSize { size } => match theme::TextSize::from_pixels(size) {
                // Exactly what a button of the settings page does: at once,
                // and written to the settings file where there is one that
                // may be written.
                Some(size) => {
                    self.note = Some(t!("notice.ai_text_size", size = size.pixels()).into_owned());
                    self.choose_text_size(size, window, cx);
                    let change = Change::TextSize {
                        size: u32::from(size.pixels()),
                    };
                    let _ = reply.send(Ok(Carried::Changed(change)));
                }
                // The gate refuses any other number before it gets here.
                None => {
                    let _ = reply.send(Err(refusal(
                        RefusalCode::Invalid,
                        "A text size is one of 12, 14, 16, 18 and 20 (pixels).",
                    )));
                }
            },
            Tool::OpenLink { url } => {
                // The gate has judged the address; the window looks at the
                // rule for links once more before it hands it to the system.
                let host = mimir_core::forge::address_host(&url);
                match host {
                    Some(host) => {
                        self.note = Some(t!("notice.ai_opened_link", host = host).into_owned());
                        self.link_opener.open(&url);
                        let _ = reply.send(Ok(Carried::Changed(Change::LinkOpened {})));
                    }
                    None => {
                        let _ = reply.send(Err(refusal(
                            RefusalCode::Invalid,
                            "This address is not one that may be opened.",
                        )));
                    }
                }
            }
            Tool::OpenReference { .. } => {
                let _ = reply.send(Err(refusal(
                    RefusalCode::Invalid,
                    "A reference is made by the gate and reaches the window as a link.",
                )));
            }
            // What the user typed last did not arrive as a whole: its
            // beginning stands in the pane, and nobody else ends that line
            // (finding R10 of the seventh review). The core holds the
            // client's input as well, for an answer still on its way here.
            Tool::WriteText { pane, .. }
            | Tool::SendKey { pane, .. }
            | Tool::RunCommand { pane, .. }
            | Tool::SendEnter { pane }
                if self.says_input_is_held(PaneId(pane)) =>
            {
                let _ = reply.send(Err(line_is_the_users()));
            }
            Tool::WriteText { pane, text } => {
                // The user sees that a client wrote, and where: never what.
                self.note = Some(t!("notice.ai_wrote", pane = pane).into_owned());
                // How much, never what.
                let change = Change::TextWritten {
                    pane,
                    bytes: u64::try_from(text.len()).unwrap_or(u64::MAX),
                    // As the keys it is, a line break is an Enter too.
                    enter: text.contains(['\r', '\n']),
                };
                let pane = PaneId(pane);
                let request = if has_keys(&text) {
                    // The gate has asked the user for this one: it goes in
                    // as the keys it is.
                    Request::Input {
                        pane,
                        bytes: text.into_bytes(),
                    }
                } else {
                    // Text, as if pasted: the program can tell it from
                    // typed keys where it knows how.
                    Request::Paste {
                        pane,
                        text,
                        confirmed: true,
                    }
                };
                self.send_for(request, change, reply, window, cx);
            }
            Tool::SendKey { pane, key } => {
                // The mode the pane's terminal is in right now decides the
                // bytes, as it does for a key the user types.
                let application_cursor = self
                    .panes
                    .get(&PaneId(pane))
                    .is_some_and(|held| held.view.read(cx).terminal().application_cursor());
                let Some(bytes) = key_bytes(key, application_cursor) else {
                    let _ = reply.send(Err(refusal(
                        RefusalCode::Invalid,
                        "This key sends nothing.",
                    )));
                    return;
                };
                // The user sees that a client sent a key, and which.
                self.note = Some(t!("notice.ai_key", pane = pane, key = key.name()).into_owned());
                let request = Request::Input {
                    pane: PaneId(pane),
                    bytes,
                };
                self.send_for(request, Change::KeySent { pane, key }, reply, window, cx);
            }
            Tool::RunCommand { pane, .. } if self.escaped.contains(&PaneId(pane)) => {
                // A shell with the keys of vi would run the characters of
                // the command one by one as commands of its line editor.
                let _ = reply.send(Err(refusal(
                    RefusalCode::Busy,
                    "Escape was pressed in the input line of this pane, so its shell may read \
                     keys as commands. Nothing was sent. Enter or Ctrl+C in the pane ends that.",
                )));
            }
            Tool::RunCommand { pane, command } => {
                // The gate has judged the command and the user or a rule of
                // theirs allowed it. The input line is emptied first (end of
                // line, then delete to its start), so that exactly this
                // command runs, then Enter.
                self.note = Some(t!("notice.ai_ran", pane = pane).into_owned());
                let mut bytes = b"\x05\x15".to_vec();
                bytes.extend(command.replace('\n', "\r").into_bytes());
                bytes.push(b'\r');
                let request = Request::Input {
                    pane: PaneId(pane),
                    bytes,
                };
                self.send_for(request, Change::CommandRun { pane }, reply, window, cx);
            }
            Tool::SendEnter { pane } => {
                self.note = Some(t!("notice.ai_entered", pane = pane).into_owned());
                let request = Request::Input {
                    pane: PaneId(pane),
                    bytes: b"\r".to_vec(),
                };
                self.send_for(request, Change::Entered { pane }, reply, window, cx);
            }
        }
        cx.notify();
    }

    /// `Ask::WriteAsPaste`: the text of a client as pasted text, between
    /// the paste marks, or not at all. The core sends it only while the
    /// program in the pane asks for the marks; otherwise it refuses, and
    /// nothing reaches the program. The pane has to be there and must not
    /// be isolated, as for every tool.
    fn write_as_paste(
        &mut self,
        pane: u64,
        text: String,
        reply: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = PaneId(pane);
        if !self.panes.contains_key(&id) || self.isolated.contains(&id) {
            let _ = reply.send(Err(refusal(RefusalCode::UnknownPane, UNKNOWN_PANE)));
            return;
        }
        if self.says_input_is_held(id) {
            let _ = reply.send(Err(line_is_the_users()));
            return;
        }
        // The user sees that a client wrote, and where: never what.
        self.note = Some(t!("notice.ai_wrote", pane = pane).into_owned());
        // How much, never what.
        let change = Change::TextWritten {
            pane,
            bytes: u64::try_from(text.len()).unwrap_or(u64::MAX),
            enter: false,
        };
        self.send_for(
            Request::PasteAsText { pane: id, text },
            change,
            reply,
            window,
            cx,
        );
    }

    /// Takes note of what goes into a pane as keys: an Escape that is no
    /// beginning of a sequence for a key (alone, or before a character as
    /// Alt sends it) until the line ends. A shell with the keys of vi
    /// (`set -o vi`) leaves its insert mode with it, and from then on takes
    /// pasted text as commands, although it waits at its prompt and asked
    /// for the paste marks (finding Q4 of the sixth review).
    pub(super) fn note_keys(&mut self, pane: PaneId, bytes: &[u8]) {
        for (at, byte) in bytes.iter().enumerate() {
            match byte {
                0x1b if !matches!(bytes.get(at + 1), Some(b'[' | b'O')) => {
                    self.escaped.insert(pane);
                }
                // Enter, and Ctrl+C, begin a new line in insert mode.
                b'\r' | b'\n' | 0x03 => {
                    self.escaped.remove(&pane);
                }
                _ => {}
            }
        }
    }

    /// Sends a request to the core and answers the gate with what became
    /// of it: `change` once the core has done it.
    fn send_for(
        &mut self,
        request: Request,
        change: Change,
        reply: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Request::Input { pane, bytes } = &request {
            self.note_keys(*pane, bytes);
            // An Enter sends a line off, whoever pressed it: "the last output"
            // is what comes behind it, for the client and for the user.
            if let Some(held) = self.panes.get(pane).filter(|_| bytes.contains(&b'\r')) {
                held.view.update(cx, |view, _| view.line_sent_off());
            }
        }
        // Enter, and a text with keys in it, go this way only with the yes of
        // the user to that very call; without one they go to the agent the
        // core proves (`Ask::Talked`). A command may run unasked.
        let has_a_yes = matches!(&request, Request::Input { bytes, .. } if bytes.contains(&b'\r'))
            && matches!(change, Change::Entered { .. } | Change::TextWritten { .. });
        let response = if has_a_yes {
            self.client.send_on_a_yes(request)
        } else {
            self.client.send_for_client(request)
        };
        cx.spawn_in(window, async move |_, _| {
            let answer = match response.await {
                Response::Done => Ok(Carried::Changed(change)),
                Response::Error { .. } => Err(refusal(
                    RefusalCode::Busy,
                    "The pane did not take it: its program has ended or does not read.",
                )),
                _ => Err(refusal(
                    RefusalCode::Busy,
                    "The core did not answer as expected.",
                )),
            };
            let _ = reply.send(answer);
        })
        .detach();
    }
}
