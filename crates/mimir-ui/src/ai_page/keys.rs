//! The part of the page "AI" about the clients the user made
//! (`docs/SPEC.md`, "Schlüssel je KI-Client"): the list of them with their
//! highest level, the program each is pinned to and the way to take one
//! away, making a new one, and its key, which is shown this once.
//!
//! The page decides nothing: it asks, and shows what the gate says
//! afterwards. The key is the one thing it keeps for itself: it is not part
//! of [`AiState`](super::AiState), goes when the user puts it away or leaves
//! the page, and is nowhere else.

use gpui::{div, prelude::*, rgb, AnyElement, Context, Div, SharedString, Window};
use mimir_core::access::{usable_client_name, ListedClient, MadeClient};
use mimir_core::client_keys::MAX_CLIENTS;
use mimir_core::seal::SealState;
use mimir_proto::control::Level;
use rust_i18n::t;

use super::{
    as_asked, bare_block, block, level_name, prose, utc_day, Act, AiPage, AiPageEvent, Button,
    Stop, Tone, OUTLINE, ROW_INSET,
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
    Remove,
}

/// What holds for a client, in one sentence; `None` where there is nothing
/// to say beside its level. `withheld`: the seals cannot be checked now.
pub fn client_says(client: &ListedClient, withheld: bool) -> Option<String> {
    if withheld {
        Some(t!("ai.key_client_withheld").into_owned())
    } else if !client.counts {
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
        (None, Some(spoke)) => t!("ai.key_not_pinned_seen", program = as_asked(spoke)),
        (None, None) => t!("ai.key_not_pinned"),
    }
    .into_owned()
}

impl AiPage {
    /// Whether an AI may be given more now: not while the vault has to be
    /// opened first, and not before the owner said how it stands.
    fn clients_grow(&self) -> bool {
        self.switchable() && self.state.seals.is_some_and(|seals| !seals.waits_for_vault())
    }

    /// Shows the key of a client that was just made. Once: it goes with the
    /// page, or when the user puts it away.
    pub fn show_made(&mut self, made: MadeClient, cx: &mut Context<Self>) {
        self.made = Some(made);
        self.new_client_level = Level::Read;
        self.client_name
            .update(cx, |field, cx| field.set_text("", cx));
        self.reveal = Some(Stop::CopyKey);
        cx.notify();
    }

    /// The client whose key the page shows, if it shows one.
    pub fn made(&self) -> Option<&MadeClient> {
        self.made.as_ref()
    }

    /// Does what an action of this part asks for.
    pub(super) fn act_on_clients(&mut self, act: Act, cx: &mut Context<Self>) {
        match act {
            Act::CopyKey if self.made.is_some() => cx.emit(AiPageEvent::ClientKeyCopied),
            Act::CopyKeyCommand if self.state.key_command.is_some() => {
                cx.emit(AiPageEvent::KeyCommandCopied);
            }
            Act::HideKey => self.made = None,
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
                    ClientControl::Pin | ClientControl::Remove => false,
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
                            cx.emit(AiPageEvent::ClientPinned(shown.id, Some(program)));
                        }
                    }
                    ClientControl::Unpin => cx.emit(AiPageEvent::ClientPinned(shown.id, None)),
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
        self.push(blocks, block().child(prose(t!("ai.keys_what").into_owned())));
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
        self.made_blocks(blocks, window, cx);
        for (row, client) in self.shown_clients.clone().iter().enumerate() {
            self.key_client_block(blocks, row, client, window, cx);
        }
        if self.clients_grow() && self.state.ai_clients.len() < MAX_CLIENTS {
            self.new_client_block(blocks, window, cx);
        }
        let limits = prose(t!("ai.keys_limits").into_owned())
            .debug_selector(|| "ai-keys-limits".into());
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
        bare_block()
            .mt(m(PAD_SMALL))
            .flex()
            .items_start()
            .gap(m(PAD_SMALL))
            .child(line)
            .child(copy)
    }

    /// The key of the client that was just made, and what to do with it.
    fn made_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(made) = self.made.clone() else {
            return;
        };
        let once = prose(t!("ai.key_once", name = as_asked(&made.name)).into_owned())
            .text_color(rgb(TEXT))
            .debug_selector(|| "ai-key-once".into());
        self.push(blocks, block().mt(m(PAD)).child(once));
        let row = self.literal_row(
            made.key.reveal().to_owned(),
            "ai-key",
            Button {
                stop: Stop::CopyKey,
                act: Act::CopyKey,
                selector: "ai-key-copy",
                label: t!("ai.key_copy").into_owned(),
                tone: Tone::Framed,
            },
            window,
            cx,
        );
        self.push(blocks, row);
        if let Some(command) = self.state.key_command.clone() {
            let how = prose(t!("ai.key_into_file").into_owned());
            self.push(blocks, block().mt(m(PAD_SMALL)).child(how));
            let row = self.literal_row(
                command,
                "ai-key-command",
                Button {
                    stop: Stop::CopyKeyCommand,
                    act: Act::CopyKeyCommand,
                    selector: "ai-key-command-copy",
                    label: t!("ai.copy").into_owned(),
                    tone: Tone::Framed,
                },
                window,
                cx,
            );
            self.push(blocks, row);
        }
        let hide = self.button(
            Button {
                stop: Stop::HideKey,
                act: Act::HideKey,
                selector: "ai-key-hide",
                label: t!("ai.key_hide").into_owned(),
                tone: Tone::Framed,
            },
            window,
            cx,
        );
        self.push(blocks, block().mt(m(PAD_SMALL)).flex().child(hide));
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
        let says = client_says(client, withheld).map(|says| {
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
        } else if readable && client.program.is_none() && client.spoke.is_some() {
            offered.push((ClientControl::Pin, "pin", t!("ai.key_pin")));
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
        let made = (client.made > 0).then(|| {
            div().child(t!("ai.key_made", day = utc_day(client.made)).into_owned())
        });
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
