//! The part of the page "AI" about the clients the user made
//! (`docs/SPEC.md`, "Schlüssel je KI-Client"): the list of them with their
//! highest level, the program each is pinned to and the way to take one
//! away, making a new one, and its key, which is shown this once.
//!
//! The page decides nothing: it asks, and shows what the gate says
//! afterwards. The key itself is in the file Mimir wrote, and the page shows
//! which that is. It has the key of a client that was just made as well, for
//! a user who wants to see it: only when they ask, once, with a warning. It
//! is not part of [`AiState`](super::AiState), goes when the user puts it
//! away or leaves the page, and has no way into the clipboard.

use gpui::{div, prelude::*, rgb, AnyElement, Context, Div, SharedString, Window};
use mimir_core::access::{usable_client_name, ListedClient, MadeClient};
use mimir_core::client_keys::{is_shell, MAX_CLIENTS};
use mimir_core::seal::SealState;
use mimir_proto::control::Level;
use rust_i18n::t;

use super::{
    as_asked, block, level_name, prose, utc_day, Act, AiPage, AiPageEvent, Button, Stop, Tone,
    OUTLINE, ROW_INSET,
};
use crate::theme::{m, LINE, PAD, PAD_SMALL, TEXT};

/// How wide a field gets at most.
const FIELD_WIDTH: f32 = 420.;

/// What the page offers at a client.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum ClientControl {
    /// The choice of this highest level.
    Level(Level),
    /// To the program that used its key last.
    Pin,
    Unpin,
    /// The command line that names its key file, into the clipboard.
    Copy,
    Remove,
}

/// What holds for a client, in one sentence; `None` where there is nothing
/// to say beside its level. `withheld`: the seals cannot be checked now.
/// `in_doubt`: it cannot be told which clients were removed, so none counts,
/// also one whose entry is in order. The page says that above the list, with
/// the way out; here it would send the user to make every client anew.
pub fn client_says(client: &ListedClient, withheld: bool, in_doubt: bool) -> Option<String> {
    if withheld {
        Some(t!("ai.key_client_withheld").into_owned())
    } else if !client.counts && !in_doubt {
        Some(t!("ai.key_client_without_seal").into_owned())
    } else {
        None
    }
}

/// Which program may use the key of a client, in one sentence. A path came
/// from the system or a file: data.
pub fn client_program_text(client: &ListedClient) -> String {
    match (&client.program, &client.spoke) {
        (Some(program), _) => t!("ai.key_pinned", program = as_asked(program)),
        (None, Some(spoke)) if is_shell(spoke) => t!("ai.key_not_pinned_shell"),
        (None, Some(spoke)) => t!("ai.key_not_pinned_seen", program = as_asked(spoke)),
        (None, None) => t!("ai.key_not_pinned"),
    }
    .into_owned()
}

impl AiPage {
    /// Whether an AI may be given more now: not while the vault has to be
    /// opened first, and not before the owner said how it stands.
    fn clients_grow(&self) -> bool {
        self.switchable()
            && self
                .state
                .seals
                .is_some_and(|seals| !seals.waits_for_vault())
    }

    /// Shows a client that was just made, with the file of its key.
    pub fn show_made(&mut self, made: MadeClient, cx: &mut Context<Self>) {
        self.made = Some(made);
        self.new_client_level = Level::Read;
        self.client_name
            .update(cx, |field, cx| field.set_text("", cx));
        self.made_shown = false;
        self.reveal = Some(Stop::HideKey);
        cx.notify();
    }

    /// The client that was just made, until the user puts it away.
    pub fn made(&self) -> Option<&MadeClient> {
        self.made.as_ref()
    }

    /// Does what an action of this part asks for.
    pub(super) fn act_on_clients(&mut self, act: Act, cx: &mut Context<Self>) {
        match act {
            Act::ShowKey => self.made_shown = self.made.is_some(),
            Act::CopyMadeCommand => {
                if let Some(made) = &self.made {
                    cx.emit(AiPageEvent::ClientCommandCopied(made.id.clone()));
                }
            }
            Act::HideKey => {
                self.made = None;
                self.made_shown = false;
            }
            Act::ClientsChecked if self.clients_grow() && self.state.clients_in_doubt => {
                cx.emit(AiPageEvent::ClientsChecked);
            }
            Act::NewClientLevel(level) => self.new_client_level = level,
            Act::AddClient if self.clients_grow() => {
                let typed = self.client_name.read(cx).text().trim().to_owned();
                self.client_name_refused = usable_client_name(&typed).is_none();
                if !self.client_name_refused {
                    cx.emit(AiPageEvent::ClientAdded(typed, self.new_client_level));
                }
            }
            // The client the user saw in that row, as it was shown.
            Act::Client(row, control) if self.switchable() => {
                let Some(shown) = self.shown_clients.get(row).cloned() else {
                    return;
                };
                let grows = match control {
                    ClientControl::Level(level) => level > shown.highest,
                    ClientControl::Unpin => true,
                    ClientControl::Pin => true,
                    ClientControl::Copy | ClientControl::Remove => false,
                };
                if grows && !self.clients_grow() {
                    return;
                }
                match control {
                    ClientControl::Level(level) if level != shown.highest => {
                        cx.emit(AiPageEvent::ClientLevelChosen(shown.id, level));
                    }
                    ClientControl::Level(_) => {}
                    ClientControl::Pin => {
                        if let Some(program) = shown.spoke {
                            cx.emit(AiPageEvent::ClientPinned(shown.id, program));
                        }
                    }
                    ClientControl::Unpin => cx.emit(AiPageEvent::ClientUnpinned(shown.id)),
                    ClientControl::Copy => {
                        cx.emit(AiPageEvent::ClientCommandCopied(shown.id));
                    }
                    ClientControl::Remove => cx.emit(AiPageEvent::ClientRemoved(shown.id)),
                }
            }
            _ => {}
        }
    }

    /// The part about clients and their keys.
    pub(super) fn key_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.section(blocks, t!("ai.keys_title").into_owned());
        self.push(
            blocks,
            block().child(prose(t!("ai.keys_what").into_owned())),
        );
        // What is on and what is missing comes first.
        if self.state.lets_nobody_in() {
            let none = prose(t!("ai.keys_none").into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "ai-keys-none".into());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(none));
        }
        match self.state.seals {
            Some(SealState::NoVault | SealState::AfterVault) => {
                let weaker = prose(t!("ai.keys_no_vault").into_owned())
                    .text_color(rgb(TEXT))
                    .debug_selector(|| "ai-keys-no-vault".into());
                self.push(blocks, block().mt(m(PAD_SMALL)).child(weaker));
            }
            Some(state) if state.waits_for_vault() => {
                let waits = prose(t!("ai.keys_wait").into_owned())
                    .text_color(rgb(TEXT))
                    .debug_selector(|| "ai-keys-wait".into());
                self.push(blocks, block().mt(m(PAD_SMALL)).child(waits));
            }
            _ => {}
        }
        self.doubt_block(blocks, window, cx);
        self.made_blocks(blocks, window, cx);
        for (row, client) in self.shown_clients.clone().iter().enumerate() {
            self.key_client_block(blocks, row, client, window, cx);
        }
        if self.clients_grow() && self.state.ai_clients.len() < MAX_CLIENTS {
            self.new_client_block(blocks, window, cx);
        }
        let limits =
            prose(t!("ai.keys_limits").into_owned()).debug_selector(|| "ai-keys-limits".into());
        self.push(blocks, block().mt(m(PAD)).child(limits));
    }

    /// A line that is there to be taken literally, with the action that
    /// copies it.
    fn literal_row(
        &mut self,
        text: String,
        name: &'static str,
        button: Button,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let copy = self.button(button, window, cx);
        let line = div()
            .debug_selector(move || name.into())
            .flex_1()
            .min_w_0()
            .px(m(PAD - OUTLINE))
            .py(m(ROW_INSET - OUTLINE))
            .border_1()
            .border_color(rgb(LINE))
            .text_color(rgb(TEXT))
            .child(text);
        block()
            .mt(m(PAD_SMALL))
            .flex()
            .items_start()
            .gap(m(PAD_SMALL))
            .child(line)
            .child(copy)
    }

    /// What the user removed cannot be told, so nobody connects: the way out
    /// is to look at the list and say so.
    fn doubt_block(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.state.clients_in_doubt {
            return;
        }
        let says = prose(t!("ai.keys_doubt").into_owned())
            .text_color(rgb(TEXT))
            .debug_selector(|| "ai-keys-doubt".into());
        self.push(blocks, block().mt(m(PAD_SMALL)).child(says));
        if self.clients_grow() {
            let checked = self.button(
                Button {
                    stop: Stop::ClientsChecked,
                    act: Act::ClientsChecked,
                    selector: "ai-keys-checked",
                    label: t!("ai.keys_checked").into_owned(),
                    tone: Tone::Framed,
                },
                window,
                cx,
            );
            self.push(blocks, block().mt(m(PAD_SMALL)).flex().child(checked));
        }
    }

    /// The client that was just made: where its key is, the command that
    /// names that file, and the key itself only if the user asks for it.
    fn made_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(made) = self.made.clone() else {
            return;
        };
        let name = as_asked(&made.name);
        let says = match &made.file {
            Some(file) => {
                let file = as_asked(&file.to_string_lossy());
                t!("ai.key_written", name = name, file = file)
            }
            None => t!("ai.key_not_written", name = name),
        };
        let says = prose(crate::page::whole_options(&says))
            .text_color(rgb(TEXT))
            .debug_selector(|| "ai-key-made".into());
        self.push(blocks, block().mt(m(PAD)).child(says));
        if let Some(command) = self.state.client_commands.get(&made.id).cloned() {
            let row = self.literal_row(
                command,
                "ai-key-command",
                Button {
                    stop: Stop::CopyMadeCommand,
                    act: Act::CopyMadeCommand,
                    selector: "ai-key-command-copy",
                    label: t!("ai.copy").into_owned(),
                    tone: Tone::Framed,
                },
                window,
                cx,
            );
            self.push(blocks, row);
        }
        if self.made_shown {
            let once = prose(t!("ai.key_once").into_owned()).text_color(rgb(TEXT));
            self.push(blocks, block().mt(m(PAD_SMALL)).child(once));
            let key = div()
                .debug_selector(|| "ai-key".into())
                .text_color(rgb(TEXT))
                .child(made.key.reveal().to_owned());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(key));
        }
        let show = (!self.made_shown).then(|| {
            self.button(
                Button {
                    stop: Stop::ShowKey,
                    act: Act::ShowKey,
                    selector: "ai-key-show",
                    label: t!("ai.key_show").into_owned(),
                    tone: Tone::Framed,
                },
                window,
                cx,
            )
        });
        let hide = self.button(
            Button {
                stop: Stop::HideKey,
                act: Act::HideKey,
                selector: "ai-key-hide",
                label: self.key_done_label(),
                tone: Tone::Framed,
            },
            window,
            cx,
        );
        let actions = block()
            .mt(m(PAD_SMALL))
            .flex()
            .flex_wrap()
            .gap(m(PAD_SMALL))
            .children(show)
            .child(hide);
        self.push(blocks, actions);
    }

    /// What the button says that ends the showing of a client just made: there is
    /// no key to put away as long as none is shown.
    pub fn key_done_label(&self) -> String {
        if self.made_shown {
            t!("ai.key_hide").into_owned()
        } else {
            t!("ai.key_done").into_owned()
        }
    }

    /// The four levels as a choice, the one that holds with a filled mark
    /// before it: told by its shape, as at the panes.
    fn client_level_choice(
        &mut self,
        name: &str,
        highest: Level,
        control: impl Fn(Level) -> (Stop, Act),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut choices = Vec::new();
        for level in Level::ALL {
            let (stop, act) = control(level);
            let holds = level == highest;
            let mark = if holds { '\u{25cf}' } else { '\u{25cb}' };
            let choice = self.button(
                Button {
                    stop,
                    act,
                    selector: "ai-key-client-level",
                    label: format!("{mark} {} {}", level.number(), level_name(level)),
                    tone: if holds { Tone::Main } else { Tone::Quiet },
                },
                window,
                cx,
            );
            let selector = format!("{name}-level-{}", level.number());
            choices.push(
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector)
                    .flex()
                    .child(choice),
            );
        }
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(m(PAD_SMALL))
            .child(
                div()
                    .pr(m(PAD_SMALL))
                    .child(t!("ai.pane_level_title").into_owned()),
            )
            .children(choices)
    }

    /// One client: its name, what holds for it, and what can be changed.
    fn key_client_block(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        row: usize,
        client: &ListedClient,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let withheld = self.state.seals.is_some_and(SealState::waits_for_vault);
        let in_doubt = self.state.clients_in_doubt;
        let says = client_says(client, withheld, in_doubt).map(|says| {
            prose(says)
                .text_color(rgb(TEXT))
                .debug_selector(move || format!("ai-key-client-{row}-says"))
        });
        let readable = client.counts || withheld;
        // Built in the order of reading: Tab goes through them so.
        let levels = readable.then(|| {
            self.client_level_choice(
                &format!("ai-key-client-{row}"),
                client.highest,
                |level| {
                    let control = ClientControl::Level(level);
                    (Stop::Client(row, control), Act::Client(row, control))
                },
                window,
                cx,
            )
        });
        let program = readable.then(|| {
            prose(client_program_text(client))
                .debug_selector(move || format!("ai-key-client-{row}-program"))
        });
        let mut offered = Vec::new();
        if readable && client.program.is_some() && self.clients_grow() {
            offered.push((ClientControl::Unpin, "unpin", t!("ai.key_unpin")));
        } else if readable
            && client.program.is_none()
            && client
                .spoke
                .as_deref()
                .is_some_and(|spoke| !is_shell(spoke))
            && self.clients_grow()
        {
            offered.push((ClientControl::Pin, "pin", t!("ai.key_pin")));
        }
        if self.state.client_commands.contains_key(&client.id) {
            offered.push((ClientControl::Copy, "copy", t!("ai.key_copy_command")));
        }
        offered.push((ClientControl::Remove, "remove", t!("ai.key_remove")));
        let actions: Vec<_> = offered
            .into_iter()
            .map(|(control, name, label)| {
                let action = self.button(
                    Button {
                        stop: Stop::Client(row, control),
                        act: Act::Client(row, control),
                        selector: "ai-key-client-action",
                        label: label.into_owned(),
                        tone: Tone::Quiet,
                    },
                    window,
                    cx,
                );
                let selector = format!("ai-key-client-{row}-{name}");
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector)
                    .flex()
                    .child(action)
            })
            .collect();
        let made = (client.made > 0)
            .then(|| div().child(t!("ai.key_made", day = utc_day(client.made)).into_owned()));
        let listed = block()
            .mt(m(PAD))
            .debug_selector(move || format!("ai-key-client-{row}"))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(m(PAD))
                    .child(
                        div()
                            .min_w_0()
                            .text_color(rgb(TEXT))
                            .child(as_asked(&client.name)),
                    )
                    .children(made),
            )
            .children(says)
            .children(levels)
            .children(program)
            .children(client.key_file.as_ref().map(|file| {
                let file = as_asked(&file.to_string_lossy());
                prose(t!("ai.key_file", file = file).into_owned())
            }))
            // The labels stand at the edge of the text.
            .child(
                div()
                    .ml(m(-PAD))
                    .flex()
                    .flex_wrap()
                    .gap_x(m(PAD_SMALL))
                    .children(actions),
            );
        self.push(blocks, listed);
    }

    /// Making a client: its name, its highest level, and the action.
    fn new_client_block(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // The field takes its place in the order of Tab before the rest.
        self.order.push(Stop::ClientName);
        let field = self.client_name.clone();
        let levels = self.client_level_choice(
            "ai-key-new",
            self.new_client_level,
            |level| (Stop::NewClientLevel(level), Act::NewClientLevel(level)),
            window,
            cx,
        );
        let add = self.button(
            Button {
                stop: Stop::ClientAdd,
                act: Act::AddClient,
                selector: "ai-key-add",
                label: t!("ai.key_add").into_owned(),
                tone: Tone::Framed,
            },
            window,
            cx,
        );
        let refused = self.client_name_refused.then(|| {
            prose(t!("ai.key_name_refused").into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "ai-key-name-refused".into())
        });
        let line = block()
            .mt(m(PAD))
            .flex()
            .flex_col()
            .gap(m(PAD_SMALL))
            .child(
                div()
                    .text_color(rgb(TEXT))
                    .child(t!("ai.key_new").into_owned()),
            )
            .child(prose(t!("ai.key_new_what").into_owned()))
            .child(
                div()
                    .debug_selector(|| "ai-key-name-field".into())
                    .min_w_0()
                    .max_w(m(FIELD_WIDTH))
                    .child(field),
            )
            .children(refused)
            .child(levels)
            .child(div().flex().child(add));
        self.push(blocks, line);
    }
}
