//! The SSH keys of Mimir in the window (`docs/SPEC.md`, "SSH-Schlüssel:
//! auf dem Hardware-Schlüssel und im Tresor").
//!
//! - **The pane menu.** "Insert public key…" in the context menu of a pane
//!   opens a bar at the bottom of the window with the keys (name, kind,
//!   fingerprint). For each: "Into the pane" writes the command that puts
//!   the key on a host into the line of that pane, without Enter, through
//!   the same way as the user's own paste (`Request::Paste`; the command is
//!   one line, so nothing asks); "Copy the command" and "Copy the public
//!   key" put the one line onto the clipboard, as everything else the
//!   window copies. Afterwards the bar offers to switch the profile of the
//!   pane's host to that key, and then to test the login with it in a pane
//!   (`workspace/connection_test.rs`).
//! - **Making a key on the hardware key.** `ssh-keygen` runs in a pane of
//!   its own (`Request::MakeHardwareSshKey`), where it asks for touch and
//!   PIN. When it has ended the core says what came of it
//!   (`Event::SshKeyMade`): made, failed (the pane stays, with the words of
//!   `ssh-keygen`), or the hardware key cannot ask for its PIN on every use;
//!   then a bar says so and offers to make the key without that, never
//!   silently.
//!
//! No tool of the control interface leads to any of this: the keys are on
//! the list of exceptions.

use gpui::{div, prelude::*, rgb, ClipboardItem, Context, Div, MouseButton, Window};
use mimir_proto::ssh::{SshKeyInfo, SshKeyKind, SshLogin};
use mimir_proto::{PaneId, Request, Response, SshKeygenOutcome, VaultWayKind};
use rust_i18n::t;

use super::{Workspace, FIRST_COLUMNS, FIRST_ROWS};
use crate::ssh_page::key_kind_text;
use crate::theme;

/// The bar of the pane menu while it is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct KeyPicker {
    /// The pane it was opened from.
    pub(super) pane: PaneId,
    pub(super) keys: Vec<SshKeyInfo>,
    /// The key the user did something with, which the bar offers to switch
    /// the profile to.
    pub(super) used: Option<String>,
}

/// What a run of `ssh-keygen` in a pane is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Keygen {
    pub(super) name: String,
    pub(super) verify_required: bool,
}

impl Workspace {
    /// Asks the core for the SSH keys of Mimir and for whether a hardware
    /// key is a way into the vault, and hands both to the page "SSH",
    /// with whether there is a pane a command can be written into. The
    /// keys go to the page "Vault" as well, which shows them among what the
    /// vault keeps: every change of a key comes through here.
    pub(super) fn load_ssh_keys(&mut self, cx: &mut Context<Self>) {
        let keys = self.client.send(Request::ListSshKeys {});
        let ways = self.client.send(Request::VaultWays {});
        cx.spawn(async move |this, cx| {
            let keys = match keys.await {
                Response::SshKeys { keys } => keys,
                _ => Vec::new(),
            };
            let recommended = matches!(
                ways.await,
                Response::VaultWays { ways, .. }
                    if ways.iter().any(|way| way.kind == VaultWayKind::HardwareKey)
            );
            let _ = this.update(cx, |this, cx| {
                this.ssh_key_list = keys.clone();
                if let Some((page, _)) = &this.vault {
                    // Only the keys: this is no answer to anything the
                    // page asked for.
                    let kept = this.vault_view().ssh_keys;
                    page.update(cx, |page, cx| page.set_ssh_keys(kept, cx));
                }
                let paste_target = this.key_target().is_some();
                if let Some((page, _)) = &this.ssh {
                    page.update(cx, |page, cx| {
                        page.set_ssh_keys(keys.clone(), cx);
                        page.set_hardware_key_recommended(recommended, cx);
                        page.set_paste_target(paste_target, cx);
                    });
                }
                if let Some(picker) = &mut this.key_picker {
                    picker.keys = keys;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The pane the page "SSH" writes the command of a key into: the one
    /// the user worked in last, while it is there.
    fn key_target(&self) -> Option<PaneId> {
        self.active.filter(|pane| self.panes.contains_key(pane))
    }

    /// "Insert public key…" in the context menu of a pane.
    pub(super) fn open_key_picker(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        self.key_picker = Some(KeyPicker {
            pane,
            keys: Vec::new(),
            used: None,
        });
        self.load_ssh_keys(cx);
        cx.notify();
    }

    /// The bar of the pane menu goes.
    pub(super) fn close_key_picker(&mut self, cx: &mut Context<Self>) {
        self.key_picker = None;
        cx.notify();
    }

    /// "Into the pane" of the bar of the pane menu.
    pub(super) fn key_into_pane(&mut self, pane: PaneId, id: &str, cx: &mut Context<Self>) {
        let Some(key) = self.known_key(id) else {
            return;
        };
        if let Some(picker) = &mut self.key_picker {
            picker.used = Some(id.to_owned());
        }
        self.paste_key(pane, &key, cx);
    }

    /// Writes the command that puts the key on a host into the line of the
    /// pane, without Enter: the way of the user's own paste, so the paste
    /// rules hold.
    fn paste_key(&mut self, pane: PaneId, key: &SshKeyInfo, cx: &mut Context<Self>) {
        if !self.panes.contains_key(&pane) {
            return;
        }
        // The core made it of the checked key: one line, nothing to end it.
        let command = key.install_command.clone();
        if command.contains(['\n', '\r']) {
            return;
        }
        let response = self.client.send(Request::Paste {
            pane,
            text: command,
            confirmed: false,
        });
        cx.spawn(async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                match response {
                    Response::Error { message, .. } => {
                        this.notice =
                            Some(t!("notice.paste_failed", reason = message).into_owned());
                    }
                    _ => {
                        this.note = Some(t!("ssh_keys.typed_into", pane = pane.0).into_owned());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Copies the command or the public key of a key, as everything else
    /// the window copies: one line onto the clipboard.
    pub(super) fn copy_key_text(&mut self, id: &str, command: bool, cx: &mut Context<Self>) {
        let Some(key) = self.known_key(id) else {
            return;
        };
        let (text, said) = if command {
            (key.install_command.clone(), t!("ssh_keys.command_copied"))
        } else {
            (key.public_key.clone(), t!("ssh_keys.public_copied"))
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.note = Some(said.into_owned());
        if let Some(picker) = &mut self.key_picker {
            picker.used = Some(id.to_owned());
        }
        cx.notify();
    }

    /// A key the bar of the pane menu lists.
    fn known_key(&self, id: &str) -> Option<SshKeyInfo> {
        self.key_picker
            .as_ref()
            .and_then(|picker| picker.keys.iter().find(|key| key.id == id).cloned())
    }

    /// The page "SSH" asked to write the command of a key into the pane the
    /// user worked in last.
    pub(super) fn key_into_pane_from_page(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(pane) = self.key_target() else {
            return;
        };
        let key = self.ssh.as_ref().and_then(|(page, _)| {
            page.read(cx)
                .ssh_keys()
                .iter()
                .find(|key| key.id == id)
                .cloned()
        });
        if let Some(key) = key {
            self.paste_key(pane, &key, cx);
        }
    }

    /// "Switch the profile to this key": the profile of the host of the
    /// pane logs in with the key from its next connection on. A bar then
    /// offers to test the login with it.
    pub(super) fn switch_profile_to_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.key_picker.clone() else {
            return;
        };
        let Some(id) = picker.used.clone() else {
            return;
        };
        let Some(key) = picker.keys.iter().find(|key| key.id == id) else {
            return;
        };
        let Some(mut profile) = self
            .pane_profiles
            .get(&picker.pane)
            .and_then(|profile| self.profiles.iter().find(|known| known.id == *profile))
            .cloned()
        else {
            return;
        };
        profile.login = match key.kind {
            SshKeyKind::HardwareKey { .. } => SshLogin::HardwareKey { key: id },
            SshKeyKind::VaultKey => SshLogin::VaultKey {
                key: id,
                ignore_forward_agent: false,
            },
        };
        let response = self.client.send(Request::SaveProfile {
            profile: Box::new(profile),
        });
        self.key_picker = None;
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match response {
                    Response::ProfileSaved { profile } => {
                        // The next step: testing the login with the key
                        // (`docs/SPEC.md`, "Verbindung testen").
                        this.test_offer = Some(profile.id.clone());
                        this.note =
                            Some(t!("ssh_keys.switched", profile = profile.label()).into_owned());
                        // The list of the profiles is the core's: asked anew.
                        this.load_profiles(window, cx);
                    }
                    Response::ProfileRefused { .. } => {
                        this.notice = Some(t!("ssh_keys.not_switched").into_owned());
                    }
                    Response::Error { message, .. } => {
                        this.notice =
                            Some(t!("notice.profile_not_saved", reason = message).into_owned());
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The page "SSH" asked for a key in the vault.
    pub(super) fn make_vault_key(&mut self, name: String, cx: &mut Context<Self>) {
        let response = self.client.send(Request::MakeVaultSshKey { name });
        cx.spawn(async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                match response {
                    Response::SshKeyMade { key } => {
                        this.note = Some(t!("ssh_keys.made", name = key.name).into_owned());
                    }
                    Response::Error { message, .. } => {
                        this.notice = Some(t!("ssh_keys.not_made", reason = message).into_owned());
                    }
                    _ => {}
                }
                this.load_ssh_keys(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The page "SSH" asked for a key on the hardware key, or the bar
    /// offered to make it without the PIN on every use: `ssh-keygen` runs
    /// in a new pane, which the window shows, so that its questions for
    /// touch and PIN are where the user looks.
    pub(super) fn make_hardware_key(
        &mut self,
        name: String,
        verify_required: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.keygen_retry = None;
        let response = self.client.send(Request::MakeHardwareSshKey {
            name: name.clone(),
            verify_required,
            columns: FIRST_COLUMNS,
            rows: FIRST_ROWS,
        });
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match response {
                    Response::PaneOpened { pane } => {
                        this.keygens.insert(
                            pane,
                            Keygen {
                                name,
                                verify_required,
                            },
                        );
                        this.note = Some(t!("ssh_keys.hardware_touch").into_owned());
                        if this.panes.contains_key(&pane) {
                            this.activate(pane, window, cx);
                        } else {
                            this.ssh_shown = false;
                        }
                    }
                    Response::Error { message, .. } => {
                        this.notice = Some(t!("ssh_keys.not_made", reason = message).into_owned());
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// What came of `ssh-keygen` in a pane.
    pub(super) fn keygen_ended(
        &mut self,
        pane: PaneId,
        outcome: SshKeygenOutcome,
        cx: &mut Context<Self>,
    ) {
        let keygen = self.keygens.get(&pane).cloned();
        match outcome {
            SshKeygenOutcome::Made { key } => {
                self.keygens.remove(&pane);
                self.note = Some(t!("ssh_keys.made", name = key.name).into_owned());
            }
            // Never silently without the PIN: the user is told, and asked.
            SshKeygenOutcome::VerifyRequiredUnsupported => {
                self.keygen_retry = keygen.map(|keygen| keygen.name);
            }
            // The pane stays with the words of `ssh-keygen` (see
            // `keeps_keygen_pane`).
            SshKeygenOutcome::Failed => {
                self.notice = Some(t!("ssh_keys.hardware_failed").into_owned());
            }
        }
        self.load_ssh_keys(cx);
        cx.notify();
    }

    /// Whether a pane whose program ended is one of `ssh-keygen` that did
    /// not make its key: it stays, so that its words are read.
    pub(super) fn keeps_keygen_pane(&self, pane: PaneId, exit: mimir_proto::Exit) -> bool {
        self.keygens.contains_key(&pane) && exit != mimir_proto::Exit::Code(0)
    }

    /// The page "SSH" asked to delete a key; the user was asked there.
    pub(super) fn delete_ssh_key(&mut self, id: String, cx: &mut Context<Self>) {
        let response = self.client.send(Request::DeleteSshKey { id });
        cx.spawn(async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                match response {
                    Response::Error { message, .. } => {
                        this.notice =
                            Some(t!("ssh_keys.not_deleted", reason = message).into_owned());
                    }
                    _ => this.note = Some(t!("ssh_keys.deleted").into_owned()),
                }
                this.load_ssh_keys(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The keys the pane menu offers, for tests: the pane and the ids.
    pub fn key_picker(&self) -> Option<(PaneId, Vec<String>)> {
        self.key_picker.as_ref().map(|picker| {
            (
                picker.pane,
                picker.keys.iter().map(|key| key.id.clone()).collect(),
            )
        })
    }

    /// The name of the key whose `ssh-keygen` the hardware key refused
    /// `verify-required` for, while the bar offers to make it without.
    pub fn keygen_retry(&self) -> Option<&str> {
        self.keygen_retry.as_deref()
    }

    /// The bar of the pane menu, or the bar that offers to make a key on
    /// the hardware key without the PIN on every use.
    pub(super) fn ssh_key_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        if let Some(name) = self.keygen_retry.clone() {
            return Some(self.keygen_retry_bar(name, cx));
        }
        let picker = self.key_picker.as_ref()?;
        let mut rows = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(theme::m(theme::PAD_SMALL));
        if picker.keys.is_empty() {
            rows = rows.child(
                div()
                    .debug_selector(|| "key-picker-none".into())
                    .child(t!("ssh_keys.picker_none").into_owned()),
            );
        }
        for (index, key) in picker.keys.iter().enumerate() {
            let pane = picker.pane;
            let (into, command, public) = (key.id.clone(), key.id.clone(), key.id.clone());
            let words = format!(
                "{} \u{b7} {} \u{b7} {}",
                key.name,
                key_kind_text(key.kind),
                key.fingerprint
            );
            rows = rows.child(
                div()
                    .debug_selector(move || format!("key-picker-{index}"))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme::m(theme::PAD))
                    .child(div().min_w_0().child(words))
                    .child(
                        bar_button(
                            format!("key-picker-into-pane-{index}"),
                            t!("ssh_keys.into_pane").into_owned(),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| this.key_into_pane(pane, &into, cx)),
                        ),
                    )
                    .child(
                        bar_button(
                            format!("key-picker-command-{index}"),
                            t!("ssh_keys.copy_command").into_owned(),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.copy_key_text(&command, true, cx)
                            }),
                        ),
                    )
                    .child(
                        bar_button(
                            format!("key-picker-public-{index}"),
                            t!("ssh_keys.copy_public").into_owned(),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.copy_key_text(&public, false, cx)
                            }),
                        ),
                    ),
            );
        }
        // After a key was used: switch the profile of the pane's host to it.
        let offer = picker
            .used
            .as_ref()
            .filter(|_| self.pane_profiles.contains_key(&picker.pane))
            .map(|_| {
                bar_button(
                    "key-picker-switch".into(),
                    t!("ssh_keys.switch_profile").into_owned(),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.switch_profile_to_key(window, cx)),
                )
            });
        let close = bar_button("key-picker-close".into(), t!("ssh_keys.close").into_owned())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close_key_picker(cx)),
            );
        Some(
            bar()
                .debug_selector(|| "key-picker".into())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(theme::m(theme::PAD_SMALL))
                        .child(t!("ssh_keys.picker_title", pane = picker.pane.0).into_owned())
                        .child(rows),
                )
                .children(offer)
                .child(close),
        )
    }

    /// The hardware key refused `verify-required`: said in Mimir's words,
    /// with the offer to make the key with touch alone, and the way out.
    fn keygen_retry_bar(&self, name: String, cx: &mut Context<Self>) -> Div {
        let retry = bar_button(
            "keygen-without-pin".into(),
            t!("ssh_keys.without_pin").into_owned(),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                this.make_hardware_key(name.clone(), false, window, cx)
            }),
        );
        let cancel = bar_button("keygen-cancel".into(), t!("ssh_keys.cancel").into_owned())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.keygen_retry = None;
                    cx.notify();
                }),
            );
        bar()
            .debug_selector(|| "keygen-retry".into())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(t!("ssh_keys.verify_required_refused").into_owned()),
            )
            .child(cancel)
            .child(retry)
    }
}

/// A bar at the bottom of the window, as the offer for tmux has it.
pub(super) fn bar() -> Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_start()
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
}

/// A button of such a bar.
pub(super) fn bar_button(name: String, label: String) -> gpui::Stateful<Div> {
    let selector = name.clone();
    div()
        .id(name)
        .debug_selector(move || selector)
        .flex_none()
        .px(theme::m(theme::PAD))
        .border_1()
        .border_color(rgb(theme::LINE))
        .text_color(rgb(theme::TEXT))
        .hover(|style| style.bg(rgb(theme::SURFACE_RAISED)))
        .child(label)
}
