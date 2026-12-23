//! The page "Known hosts" (docs/SPEC.md, "Seite 'Bekannte Hosts' und ein
//! geänderter Host-Schlüssel"; owner's decision D12): the keys Mimir's
//! connections trust, and the guided way out of a host key that changed.
//!
//! # What the page is for
//!
//! - **It shows, and decides nothing.** The owner fills in what the core
//!   read ([`Known`], [`Changed`]); what the user wants comes out as a
//!   [`KnownHostsEvent`]. The core checks everything again.
//! - **Whose file a key is in is never in doubt.** Mimir's own file stands
//!   in a section of its own. The files of the user and the system stand in
//!   another one that says they are only read.
//! - **No button takes a changed key as it comes.** The new fingerprint
//!   stands at the top with every old one, its file and its line. An old
//!   entry of Mimir's file goes only once the end of the new fingerprint is
//!   typed, as the user read it at the host itself. Enter in the field sends
//!   nothing. For any other file the page shows the exact command and copies
//!   it; Mimir runs it nowhere.
//! - **The new key is `ssh`'s to ask about**, in the pane of the next
//!   connection: the page only leads there.
//! - **Everything read from a file is data** ([`as_data`]).
//!
//! # The look
//!
//! Built like the page "Verlauf" ([`crate::record_page`]): the band with the
//! name, "Read again" and the way back, then sections with their name on a
//! rule. A key is one row: whom it is for, its kind, its fingerprint, where
//! it stands; what does not fit goes to the next line, whole.
//!
//! # The keyboard
//!
//! Tab walks the actions in the order they are read, the field among them.
//! Enter and Space press an action, the arrow keys and the page keys scroll,
//! Escape leaves the page.

use std::collections::HashMap;

use gpui::{
    actions, div, point, prelude::*, px, rgb, AnyElement, App, Context, Div, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, KeyBinding, MouseButton, MouseDownEvent, ScrollHandle,
    SharedString, Stateful, Subscription, Window,
};
use mimir_proto::ssh::{HostKeyFingerprint, KeyToldBy, KnownHostKey, KnownHostsCheck};
use mimir_proto::PaneId;
use rust_i18n::t;

use crate::ai_page::as_data;
use crate::page::{self, Tone};
use crate::text_field::{self, TextField, TextFieldEvent};
use crate::theme::{
    self, m, INDENT, MONO_FONT, PAD, PAD_SMALL, ROW_HEIGHT, SURFACE_RAISED, TEXT, TEXT_LINE,
    TEXT_MUTED, TEXT_SIZE,
};

actions!(
    known_hosts_page,
    [
        /// Goes back to the panes.
        Close,
        /// Gives the keyboard to the next control.
        FocusNext,
        /// Gives the keyboard to the one before.
        FocusPrevious,
        /// Does what a click on the action with the keyboard does.
        Press,
        /// Scrolls the page up by a few lines.
        ScrollUp,
        /// Scrolls the page down by a few lines.
        ScrollDown,
        /// Scrolls the page up by what the window shows of it.
        PageUp,
        /// Scrolls the page down by what the window shows of it.
        PageDown,
    ]
);

const KEY_CONTEXT: &str = "KnownHostsPage";
const CONTROL_CONTEXT: &str = "KnownHostsControl";
/// How wide a sentence that explains gets at most.
const PROSE_WIDTH: f32 = INDENT * 36.;
/// Whom a key is for: 32 cells.
const NAME_COLUMN: f32 = INDENT * 16.;
/// The kind of a key: 22 cells, `ecdsa-sha2-nistp256` has 19.
const KIND_COLUMN: f32 = INDENT * 11.;
/// The field for the end of a fingerprint.
const FIELD_WIDTH: f32 = INDENT * 14.;
const SCROLL_STEP: f32 = 3. * ROW_HEIGHT;

/// Registers the key bindings of the page. They only apply while the page
/// has the keyboard.
pub fn init(cx: &mut App) {
    text_field::init(cx);
    cx.bind_keys([
        KeyBinding::new("escape", Close, Some(KEY_CONTEXT)),
        KeyBinding::new("tab", FocusNext, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrevious, Some(KEY_CONTEXT)),
        KeyBinding::new("enter", Press, Some(CONTROL_CONTEXT)),
        KeyBinding::new("space", Press, Some(CONTROL_CONTEXT)),
        KeyBinding::new("up", ScrollUp, Some(KEY_CONTEXT)),
        KeyBinding::new("down", ScrollDown, Some(KEY_CONTEXT)),
        KeyBinding::new("pageup", PageUp, Some(KEY_CONTEXT)),
        KeyBinding::new("pagedown", PageDown, Some(KEY_CONTEXT)),
    ]);
}

/// The known hosts as the core read them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Known {
    /// Where Mimir's own file is or would be.
    pub own_file: Option<String>,
    /// Whether it is as Mimir left it.
    pub own_check: KnownHostsCheck,
    /// The digest of what was read, for the user's word that it is right.
    pub own_digest: Option<String>,
    pub own: Vec<KnownHostKey>,
    /// Lines of it Mimir reads no key from.
    pub other_lines: u32,
    /// What the other files have for the hosts of the profiles.
    pub others: Vec<KnownHostKey>,
    /// Hosts and files that could not be read about.
    pub unread: Vec<String>,
}

/// A host that sent another key than the known one, to the connection of
/// this pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    pub pane: PaneId,
    /// The host as `ssh` looks it up.
    pub host: String,
    /// The key it sent.
    pub sent: HostKeyFingerprint,
    /// Where that fingerprint comes from.
    pub told_by: KeyToldBy,
    /// Every entry that names another key for it.
    pub old: Vec<KnownHostKey>,
    /// Every file `ssh` reads was read.
    pub complete: bool,
}

/// What the page asks of its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KnownHostsEvent {
    /// The user wants back to the panes.
    Closed,
    /// The user wants the files read again.
    RefreshRequested,
    /// The user typed the end of the new fingerprint and wants this old key
    /// gone from Mimir's own file.
    RemoveRequested {
        pane: PaneId,
        line: u32,
        old: HostKeyFingerprint,
        sent: HostKeyFingerprint,
        typed: String,
    },
    /// The user looked at Mimir's own file and says that it is right as
    /// the page shows it: the digest of what was shown.
    ConfirmRequested(String),
    /// The user wants this command in the clipboard.
    CommandCopied(String),
    /// No old entry is left: the user wants the host of this pane connected
    /// again. `ssh` asks about the new key there.
    ConnectRequested(PaneId),
}

/// A word for a shell, whatever is in it.
fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// The command that removes the keys of a host from a file that is not
/// Mimir's. `None` where a name could not be shown as it is: what the user
/// reads and what is copied are the same.
pub fn removal_command(host: &str, file: &str) -> Option<String> {
    let plain = |text: &str| !text.is_empty() && as_data(text) == text;
    (plain(host) && plain(file))
        .then(|| format!("ssh-keygen -R {} -f {}", quoted(host), quoted(file)))
}

/// Where a key stands, in words.
pub fn place_text(key: &KnownHostKey) -> String {
    t!(
        "known_hosts.place",
        file = as_data(&key.file),
        line = key.line
    )
    .into_owned()
}

/// Whom a key is for, in words: the names in its line, or the host a hashed
/// line was found for.
pub fn names_text(key: &KnownHostKey) -> String {
    if !key.names.is_empty() {
        return as_data(&key.names.join(", "));
    }
    match &key.host {
        Some(host) => t!("known_hosts.hashed_for", host = as_data(host)).into_owned(),
        None => t!("known_hosts.hashed_name").into_owned(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Stop {
    Again,
    Back,
    /// The field for the end of the new fingerprint.
    Typed,
    /// The action at the old entry in this row.
    Old(usize),
    Connect,
    /// "Right as it stands" at Mimir's own file.
    Confirm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Close,
    Refresh,
    /// Remove the old entry in this row, or copy the command for it.
    Remove(usize),
    Copy(usize),
    Connect,
    Confirm,
}

/// The page "Known hosts". See the module documentation.
pub struct KnownHostsPage {
    /// `None` until the core has answered.
    known: Option<Known>,
    changed: Option<Changed>,
    /// Why the last wish was not done, in the core's words.
    problem: Option<String>,
    /// The user pressed "remove" with something else typed.
    mismatch: bool,
    field: Entity<TextField>,
    handles: HashMap<Stop, FocusHandle>,
    order: Vec<Stop>,
    place: HashMap<Stop, usize>,
    placed: usize,
    reveal: Option<Stop>,
    scroll: ScrollHandle,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<KnownHostsEvent> for KnownHostsPage {}

impl KnownHostsPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let field = cx.new(TextField::new);
        // Enter in the field ("Submitted") sends nothing on purpose.
        let subscription =
            cx.subscribe(&field, |this: &mut Self, _, event: &TextFieldEvent, cx| {
                if *event == TextFieldEvent::Changed && this.mismatch {
                    this.mismatch = false;
                    cx.notify();
                }
            });
        Self {
            known: None,
            changed: None,
            problem: None,
            mismatch: false,
            field,
            handles: HashMap::new(),
            order: Vec::new(),
            place: HashMap::new(),
            placed: 0,
            reveal: None,
            scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        }
    }

    /// What the core read of the files.
    pub fn set_known(&mut self, known: Known, cx: &mut Context<Self>) {
        self.known = Some(known);
        cx.notify();
    }

    pub fn known(&self) -> Option<&Known> {
        self.known.as_ref()
    }

    /// The host whose key changed, or that there is none. Another host or
    /// another new key empties the field: what was typed was for the one
    /// before.
    pub fn set_changed(&mut self, changed: Option<Changed>, cx: &mut Context<Self>) {
        let about = |changed: &Option<Changed>| {
            changed
                .as_ref()
                .map(|changed| (changed.pane, changed.host.clone(), changed.sent.clone()))
        };
        if about(&self.changed) != about(&changed) {
            self.field.update(cx, |field, cx| field.set_text("", cx));
            self.mismatch = false;
        }
        self.changed = changed;
        cx.notify();
    }

    pub fn changed(&self) -> Option<&Changed> {
        self.changed.as_ref()
    }

    /// Why the last wish was not done; `None` takes the words away.
    pub fn set_problem(&mut self, problem: Option<String>, cx: &mut Context<Self>) {
        self.problem = problem;
        cx.notify();
    }

    /// Whether the page says that what was typed is not the end of the new
    /// fingerprint.
    pub fn says_mismatch(&self) -> bool {
        self.mismatch
    }

    fn handle(&mut self, stop: Stop, cx: &mut Context<Self>) -> FocusHandle {
        match stop {
            Stop::Typed => self.field.focus_handle(cx),
            other => self
                .handles
                .entry(other)
                .or_insert_with(|| cx.focus_handle())
                .clone(),
        }
    }

    fn has_keyboard(&self, stop: Stop, window: &Window, cx: &App) -> bool {
        match stop {
            Stop::Typed => self.field.focus_handle(cx).is_focused(window),
            other => self
                .handles
                .get(&other)
                .is_some_and(|handle| handle.is_focused(window)),
        }
    }

    fn focused_stop(&self, window: &Window, cx: &App) -> Option<Stop> {
        self.order
            .iter()
            .copied()
            .find(|stop| self.has_keyboard(*stop, window, cx))
    }

    fn owns_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.focus_handle.is_focused(window)
            || self.field.focus_handle(cx).is_focused(window)
            || self
                .handles
                .values()
                .any(|handle| handle.is_focused(window))
    }

    fn focus_stop(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) {
        self.handle(stop, cx).focus(window, cx);
        self.reveal = Some(stop);
        cx.notify();
    }

    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.order.len();
        if count == 0 {
            return;
        }
        let at = self
            .focused_stop(window, cx)
            .and_then(|stop| self.order.iter().position(|other| *other == stop));
        let stop = match at {
            Some(at) if forward => self.order[(at + 1) % count],
            Some(at) => self.order[(at + count - 1) % count],
            None => Stop::Back,
        };
        self.focus_stop(stop, window, cx);
    }

    fn scroll_by(&mut self, down: f32, cx: &mut Context<Self>) {
        let offset = self.scroll.offset();
        self.scroll.set_offset(point(offset.x, offset.y - px(down)));
        cx.notify();
    }

    fn page_step(&self, window: &Window) -> f32 {
        let room = f32::from(self.scroll.bounds().size.height);
        let row = ROW_HEIGHT * theme::scale(window);
        (room - 2. * row).max(row)
    }

    fn pressed(&mut self, stop: Stop, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Close => cx.emit(KnownHostsEvent::Closed),
            Act::Refresh => {
                self.focus_stop(stop, window, cx);
                self.problem = None;
                cx.emit(KnownHostsEvent::RefreshRequested);
            }
            Act::Remove(row) => self.ask_to_remove(row, window, cx),
            Act::Copy(row) => {
                self.focus_stop(stop, window, cx);
                let command = self.changed.as_ref().and_then(|changed| {
                    removal_command(&changed.host, &changed.old.get(row)?.file)
                });
                if let Some(command) = command {
                    cx.emit(KnownHostsEvent::CommandCopied(command));
                }
            }
            Act::Confirm => {
                self.focus_stop(Stop::Again, window, cx);
                self.problem = None;
                let digest = self
                    .known
                    .as_ref()
                    .and_then(|known| known.own_digest.clone());
                if let Some(digest) = digest {
                    cx.emit(KnownHostsEvent::ConfirmRequested(digest));
                }
            }
            Act::Connect => {
                if let Some(changed) = self.changed.as_ref().filter(|found| found.old.is_empty()) {
                    cx.emit(KnownHostsEvent::ConnectRequested(changed.pane));
                }
            }
        }
        cx.notify();
    }

    /// "Remove the old entry" at this row: only an entry of Mimir's own
    /// file, and only with the end of the new fingerprint typed. Else the
    /// page says that it does not fit, and the keyboard goes to the field.
    fn ask_to_remove(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.field.read(cx).text().to_owned();
        let Some(changed) = &self.changed else {
            return;
        };
        let Some(old) = changed.old.get(row).filter(|old| old.own) else {
            return;
        };
        if !changed.sent.is_confirmed_by(&typed) {
            self.mismatch = true;
            self.focus_stop(Stop::Typed, window, cx);
            return;
        }
        let wish = KnownHostsEvent::RemoveRequested {
            pane: changed.pane,
            line: old.line,
            old: old.fingerprint.clone(),
            sent: changed.sent.clone(),
            typed,
        };
        self.problem = None;
        self.focus_stop(Stop::Again, window, cx);
        cx.emit(wish);
    }

    fn close(&mut self, _: &Close, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(KnownHostsEvent::Closed);
    }

    fn field_cancelled(
        &mut self,
        _: &text_field::Cancel,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        cx.emit(KnownHostsEvent::Closed);
    }

    fn focus_next(&mut self, _: &FocusNext, window: &mut Window, cx: &mut Context<Self>) {
        self.step(true, window, cx);
    }

    fn focus_previous(&mut self, _: &FocusPrevious, window: &mut Window, cx: &mut Context<Self>) {
        self.step(false, window, cx);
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

    /// Brings the stop that got the keyboard into view, and sees to it that
    /// the keyboard is on something that is shown.
    fn settle_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(stop) = self.reveal.take() {
            match self.place.get(&stop) {
                Some(0) => self.scroll.set_offset(point(px(0.), px(0.))),
                Some(block) => self.scroll.scroll_to_item(*block),
                None => {}
            }
        }
        if !self.owns_keyboard(window, cx) || self.focused_stop(window, cx).is_some() {
            return;
        }
        let handle = self.handle(Stop::Back, cx);
        window.defer(cx, move |window, cx| handle.focus(window, cx));
    }

    /// Adds a block to the page. The stops built since the last one are in
    /// it.
    fn push(&mut self, blocks: &mut Vec<AnyElement>, block: impl IntoElement) {
        let index = blocks.len();
        for stop in &self.order[self.placed..] {
            self.place.insert(*stop, index);
        }
        self.placed = self.order.len();
        blocks.push(block.into_any_element());
    }

    fn button(
        &mut self,
        (stop, act): (Stop, Act),
        selector: String,
        label: String,
        tone: Tone,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.order.push(stop);
        let handle = self.handle(stop, cx);
        let action = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .track_focus(&handle)
            .key_context(CONTROL_CONTEXT)
            .on_action(cx.listener(move |this, _: &Press, window, cx| {
                this.pressed(stop, act, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if event.click_count <= 1 {
                        this.pressed(stop, act, window, cx);
                    }
                }),
            );
        page::button_look(action, tone, handle.is_focused(window))
            .hover(|style| style.bg(rgb(SURFACE_RAISED)).text_color(rgb(TEXT)))
            .child(label)
    }

    fn band(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let again = self.button(
            (Stop::Again, Act::Refresh),
            "known-hosts-again".into(),
            t!("known_hosts.again").into_owned(),
            Tone::Plain,
            window,
            cx,
        );
        let back = self.button(
            (Stop::Back, Act::Close),
            "known-hosts-back".into(),
            t!("known_hosts.back").into_owned(),
            Tone::Plain,
            window,
            cx,
        );
        self.placed = self.order.len();
        page::band()
            .debug_selector(|| "known-hosts-band".into())
            .child(page::band_title(t!("known_hosts.title").into_owned()))
            .child(again)
            .child(back)
    }

    /// The host whose key changed: what it can mean, how to check it, the
    /// new fingerprint, every old one with its place, and what can be done
    /// about each.
    fn changed_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(changed) = self.changed.clone() else {
            return;
        };
        let host = as_data(&changed.host);
        let title = said(t!("known_hosts.changed_title", host = host).into_owned())
            .text_color(rgb(TEXT))
            .font_weight(FontWeight::BOLD)
            .debug_selector(|| "known-hosts-changed".into());
        self.push(blocks, block().child(title));
        let means = said(t!("known_hosts.changed_means").into_owned())
            .text_color(rgb(TEXT))
            .debug_selector(|| "known-hosts-means".into());
        self.push(blocks, block().mt(m(PAD_SMALL)).child(means));
        self.push(
            blocks,
            block()
                .mt(m(PAD_SMALL))
                .child(said(t!("known_hosts.changed_check").into_owned())),
        );
        let sent = labelled(
            t!("known_hosts.sent").into_owned(),
            changed.sent.as_str().to_owned(),
        )
        .debug_selector(|| "known-hosts-sent".into());
        self.push(blocks, block().mt(m(PAD)).child(sent));
        let told_by = match changed.told_by {
            KeyToldBy::Handed => said(t!("known_hosts.sent_handed").into_owned())
                .debug_selector(|| "known-hosts-sent-handed".into()),
            KeyToldBy::Terminal => said(t!("known_hosts.sent_by_terminal").into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "known-hosts-sent-by-terminal".into()),
        };
        self.push(blocks, block().mt(m(PAD_SMALL)).child(told_by));

        // The field stands once, under the new fingerprint, and only where
        // there is something of Mimir's to remove.
        if changed.old.iter().any(|old| old.own) {
            self.order.push(Stop::Typed);
            let field = div()
                .debug_selector(|| "known-hosts-typed".into())
                .w(m(FIELD_WIDTH))
                .max_w_full()
                .child(self.field.clone());
            let mismatch = self.mismatch.then(|| {
                said(t!("known_hosts.mismatch").into_owned())
                    .text_color(rgb(TEXT))
                    .font_weight(FontWeight::BOLD)
                    .debug_selector(|| "known-hosts-mismatch".into())
            });
            let typed = block()
                .mt(m(PAD))
                .flex()
                .flex_col()
                .gap(m(PAD_SMALL))
                .child(said(
                    t!("known_hosts.type_end", count = HostKeyFingerprint::CHECKED).into_owned(),
                ))
                .child(field)
                .children(mismatch);
            self.push(blocks, typed);
        }
        for (row, old) in changed.old.iter().enumerate() {
            self.old_entry(blocks, row, &changed.host, old, window, cx);
        }
        if !changed.complete {
            let more = said(t!("known_hosts.incomplete").into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "known-hosts-incomplete".into());
            self.push(blocks, block().mt(m(PAD)).child(more));
        }
        if changed.old.is_empty() {
            let connect = self.button(
                (Stop::Connect, Act::Connect),
                "known-hosts-connect".into(),
                t!("known_hosts.connect").into_owned(),
                Tone::Primary,
                window,
                cx,
            );
            let done = block()
                .mt(m(PAD))
                .flex()
                .flex_col()
                .items_start()
                .gap(m(PAD_SMALL))
                .child(
                    said(t!("known_hosts.nothing_left").into_owned())
                        .text_color(rgb(TEXT))
                        .debug_selector(|| "known-hosts-nothing-left".into()),
                )
                .child(connect);
            self.push(blocks, done);
        }
    }

    /// One old entry of the host whose key changed, with what can be done
    /// about it.
    fn old_entry(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        row: usize,
        host: &str,
        old: &KnownHostKey,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let entry = block()
            .debug_selector(move || format!("known-hosts-old-{row}"))
            .mt(m(PAD))
            .flex()
            .flex_col()
            .items_start()
            .gap(m(PAD_SMALL))
            .child(labelled(
                t!("known_hosts.old").into_owned(),
                old.fingerprint.as_str().to_owned(),
            ))
            .child(div().child(place_text(old)));
        let entry = if old.own {
            let remove = self.button(
                (Stop::Old(row), Act::Remove(row)),
                format!("known-hosts-remove-{row}"),
                t!("known_hosts.remove").into_owned(),
                Tone::Plain,
                window,
                cx,
            );
            entry.child(remove)
        } else {
            let entry = entry.child(said(t!("known_hosts.not_ours").into_owned()));
            match removal_command(host, &old.file) {
                Some(command) => {
                    let copy = self.button(
                        (Stop::Old(row), Act::Copy(row)),
                        format!("known-hosts-copy-{row}"),
                        t!("known_hosts.copy").into_owned(),
                        Tone::Plain,
                        window,
                        cx,
                    );
                    entry
                        .child(
                            div()
                                .debug_selector(move || format!("known-hosts-command-{row}"))
                                .max_w_full()
                                .text_color(rgb(TEXT))
                                .child(command),
                        )
                        .child(copy)
                }
                None => entry,
            }
        };
        self.push(blocks, entry);
    }

    /// The keys of Mimir's own file, and apart from them what the other
    /// files say.
    fn known_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(known) = self.known.clone() else {
            let reading = said(t!("known_hosts.reading").into_owned())
                .debug_selector(|| "known-hosts-reading".into());
            self.push(blocks, block().child(reading));
            return;
        };
        let section = page::section(t!("known_hosts.own_title").into_owned());
        self.push(blocks, block().child(section));
        let what = match &known.own_file {
            Some(file) => t!("known_hosts.own_what", file = as_data(file)),
            None => t!("known_hosts.own_nowhere"),
        };
        self.push(blocks, block().child(said(what.into_owned())));
        if known.own.is_empty() && known.own_file.is_some() {
            let none = said(t!("known_hosts.own_none").into_owned())
                .debug_selector(|| "known-hosts-own-none".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(none));
        }
        for (row, key) in known.own.iter().enumerate() {
            let where_it_is = t!("known_hosts.line", line = key.line).into_owned();
            self.push(
                blocks,
                key_row(format!("known-hosts-own-{row}"), key, where_it_is),
            );
        }
        if known.other_lines > 0 {
            let lines = said(t!("known_hosts.other_lines", count = known.other_lines).into_owned())
                .debug_selector(|| "known-hosts-other-lines".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(lines));
        }
        // What is not as Mimir left it, below the keys it is about: the
        // user reads them, then says whether they are right.
        let differs = match known.own_check {
            KnownHostsCheck::AsSealed => None,
            KnownHostsCheck::Differs => Some((t!("known_hosts.own_differs"), true)),
            KnownHostsCheck::NotSealed => Some((t!("known_hosts.own_not_sealed"), true)),
            KnownHostsCheck::NotChecked => Some((t!("known_hosts.own_not_checked"), false)),
        };
        if let Some((words, can_confirm)) = differs {
            let words = said(words.into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "known-hosts-own-differs".into());
            self.push(blocks, block().mt(m(PAD)).child(words));
            if can_confirm && known.own_digest.is_some() {
                let confirm = self.button(
                    (Stop::Confirm, Act::Confirm),
                    "known-hosts-own-confirm".into(),
                    t!("known_hosts.own_confirm").into_owned(),
                    Tone::Plain,
                    window,
                    cx,
                );
                self.push(blocks, block().mt(m(PAD_SMALL)).flex().child(confirm));
            }
        }

        let section = page::section(t!("known_hosts.others_title").into_owned());
        self.push(blocks, block().child(section));
        self.push(
            blocks,
            block().child(said(t!("known_hosts.others_what").into_owned())),
        );
        if known.others.is_empty() {
            let none = said(t!("known_hosts.others_none").into_owned())
                .debug_selector(|| "known-hosts-others-none".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(none));
        }
        for (row, key) in known.others.iter().enumerate() {
            self.push(
                blocks,
                key_row(format!("known-hosts-other-{row}"), key, place_text(key)),
            );
        }
        if !known.unread.is_empty() {
            let names: Vec<String> = known.unread.iter().map(|name| as_data(name)).collect();
            let unread = said(t!("known_hosts.unread", names = names.join(", ")).into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "known-hosts-unread".into());
            self.push(blocks, block().mt(m(PAD)).child(unread));
        }
    }
}

fn block() -> Div {
    div().flex_none().w_full().px(m(PAD))
}

fn said(text: String) -> Div {
    page::note(text).max_w(m(PROSE_WIDTH))
}

/// A name and a fingerprint beside it, or under it where there is no room.
/// The fingerprint is as bright as text that is read, in the letters of the
/// terminal, so that it can be compared character by character.
fn labelled(name: String, fingerprint: String) -> Div {
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .gap_x(m(PAD))
        .child(div().w(m(NAME_COLUMN)).max_w_full().child(name))
        .child(div().min_w_0().text_color(rgb(TEXT)).child(fingerprint))
}

/// One key as a row; what does not fit goes to the next line, whole.
fn key_row(selector: String, key: &KnownHostKey, where_it_is: String) -> Div {
    block()
        .debug_selector(move || selector)
        .mt(m(PAD_SMALL))
        .flex()
        .flex_wrap()
        .gap_x(m(PAD))
        .child(
            div()
                .w(m(NAME_COLUMN))
                .max_w_full()
                .text_color(rgb(TEXT))
                .child(names_text(key)),
        )
        .child(
            div()
                .w(m(KIND_COLUMN))
                .max_w_full()
                .child(as_data(&key.kind)),
        )
        .child(
            div()
                .min_w_0()
                .text_color(rgb(TEXT))
                .child(key.fingerprint.as_str().to_owned()),
        )
        .child(div().min_w_0().child(where_it_is))
}

impl Focusable for KnownHostsPage {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for KnownHostsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.order.clear();
        self.place.clear();
        self.placed = 0;

        let band = self.band(window, cx);
        let mut blocks = Vec::new();
        if let Some(problem) = &self.problem {
            let problem = said(t!("known_hosts.not_done", reason = as_data(problem)).into_owned())
                .text_color(rgb(TEXT))
                .font_weight(FontWeight::BOLD)
                .debug_selector(|| "known-hosts-problem".into());
            self.push(&mut blocks, block().mb(m(PAD)).child(problem));
        }
        self.changed_blocks(&mut blocks, window, cx);
        self.known_blocks(&mut blocks, window, cx);
        let note = said(t!("known_hosts.no_ai").into_owned());
        self.push(&mut blocks, block().mt(m(2. * PAD)).child(note));
        self.settle_keyboard(window, cx);

        let main = div()
            .id("known-hosts-main")
            .debug_selector(|| "known-hosts-main".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .max_w(page::main_width())
            .py(m(PAD))
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(blocks);

        div()
            .debug_selector(|| "known-hosts-page".into())
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::close))
            .on_action(cx.listener(Self::focus_next))
            .on_action(cx.listener(Self::focus_previous))
            .on_action(cx.listener(Self::scroll_up))
            .on_action(cx.listener(Self::scroll_down))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .capture_action(cx.listener(Self::field_cancelled))
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                if this.owns_keyboard(window, cx) {
                    window.prevent_default();
                }
            }))
            .font_family(MONO_FONT)
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .text_color(rgb(TEXT_MUTED))
            .child(band)
            .child(main)
    }
}
