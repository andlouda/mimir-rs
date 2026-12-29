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
//!   PIN. The pane is called for what runs in it ("ssh-keygen: new key
//!   Stick"), without a name of the pane that would be kept. When it has
//!   ended the core says what came of it (`Event::SshKeyMade`): made (the
//!   pane closes, and a request from the page "SSH" leads back there, to
//!   the profile as the user left it), failed (the pane stays, with the
//!   words of `ssh-keygen`), or the hardware key cannot ask for its PIN on
//!   every use; then a bar says so and offers to make the key without
//!   that, never silently.
//!
//! No tool of the control interface leads to any of this: the keys are on
//! the list of exceptions.

use gpui::{div, prelude::*, rgb, ClipboardItem, Context, Div, MouseButton, Window};
use mimir_proto::ssh::{SshKeyInfo, SshKeyKind, SshLogin};
use mimir_proto::{PaneId, Request, Response, SshKeygenOutcome, VaultWayKind};
use rust_i18n::t;

use super::{Workspace, FIRST_COLUMNS, FIRST_ROWS};
use crate::ssh_page::{key_kind_text, key_standing_text};
use crate::theme;

/// The least width the words of a key keep beside its buttons, at the
/// default text size: 24 cells. Where less is left, the buttons go under
/// the words.
const KEY_WORDS_MIN: f32 = theme::INDENT * 12.;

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
    /// The user asked for it on the page "SSH": once the key is made the
    /// window goes back there, to the profile they were editing.
    pub(super) from_page: bool,
    /// `ssh-keygen` made the key; the pane closes on its own.
    pub(super) made: bool,
    /// The pane went before the core said what came of it.
    pub(super) gone: bool,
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
                    let view = this.vault_view();
                    page.update(cx, |page, cx| {
                        page.set_ssh_keys(view.ssh_keys, cx);
                        page.set_key_users(view.key_users, cx);
                    });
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
        // The core made it of the key it held against the vault: one line,
        // nothing to end it. Of an entry it could not check there is none,
        // and the user is told why.
        let Some(command) = key.command().map(str::to_owned) else {
            self.notice = key_standing_text(key.standing);
            cx.notify();
            return;
        };
        if command.contains(['\n', '\r']) {
            return;
        }
        let number = self.next_input_number();
        let response = self.client.send(Request::Paste {
            pane,
            text: command,
            confirmed: false,
        });
        cx.spawn(async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                this.input_answered(pane, number, &response, cx);
                match response {
                    Response::Error { code, message } => {
                        let reason = crate::refusal::reason(code, &message);
                        this.notice = Some(t!("notice.paste_failed", reason = reason).into_owned());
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
        // Only of a key the core held against the vault.
        let copied = if command {
            key.command()
                .map(|text| (text.to_owned(), t!("ssh_keys.command_copied")))
        } else {
            key.checked_public_key()
                .map(|text| (text.to_owned(), t!("ssh_keys.public_copied")))
        };
        let Some((text, said)) = copied else {
            self.notice = key_standing_text(key.standing);
            cx.notify();
            return;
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
        let key_name = key.name.clone();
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
                        this.note = Some(switched_words(
                            &key_name,
                            &profile.label(),
                            &rust_i18n::locale(),
                        ));
                        // The list of the profiles is the core's: asked anew.
                        this.load_profiles(window, cx);
                    }
                    Response::ProfileRefused { .. } => {
                        this.notice = Some(t!("ssh_keys.not_switched").into_owned());
                    }
                    Response::Error { code, message } => {
                        let reason = crate::refusal::profile_not_saved(code, &message);
                        this.notice =
                            Some(t!("notice.profile_not_saved", reason = reason).into_owned());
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
                    Response::Error { code, message } => {
                        let reason = crate::refusal::reason(code, &message);
                        this.notice = Some(t!("ssh_keys.not_made", reason = reason).into_owned());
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
        from_page: bool,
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
                                from_page,
                                made: false,
                                gone: false,
                            },
                        );
                        this.note = Some(t!("ssh_keys.hardware_touch").into_owned());
                        if this.panes.contains_key(&pane) {
                            this.activate_later(pane, window, cx);
                        } else if !this.secret_page_open() {
                            this.ssh_shown = false;
                        }
                        // Its header and its row say what runs in it.
                        this.update_sidebar(cx);
                    }
                    Response::Error { code, message } => {
                        let reason = crate::refusal::reason(code, &message);
                        this.notice = Some(t!("ssh_keys.not_made", reason = reason).into_owned());
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// What came of `ssh-keygen` in a pane. A key made at the request of
    /// the page "SSH" brings the window back to that page, with the
    /// profile as the user left it: its pane closes on its own, before or
    /// after this.
    pub(super) fn keygen_ended(
        &mut self,
        pane: PaneId,
        outcome: SshKeygenOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keygen = self.keygens.get(&pane).cloned();
        let gone = keygen.as_ref().is_some_and(|keygen| keygen.gone);
        // A pane that is gone has nothing left to be told.
        if gone {
            self.keygens.remove(&pane);
        }
        match outcome {
            SshKeygenOutcome::Made { key } => {
                self.note = Some(t!("ssh_keys.made", name = key.name).into_owned());
                let from_page = keygen.as_ref().is_some_and(|keygen| keygen.from_page);
                if from_page && gone {
                    self.show_ssh(window, cx);
                } else if from_page {
                    // The pane closes next; back to the page then.
                    if let Some(kept) = self.keygens.get_mut(&pane) {
                        kept.made = true;
                    }
                } else {
                    self.keygens.remove(&pane);
                }
            }
            // Never silently without the PIN: the user is told, and asked.
            SshKeygenOutcome::VerifyRequiredUnsupported => {
                self.keygen_retry = keygen;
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

    /// The pane of a run of `ssh-keygen` goes. Whether the window goes back
    /// to the page "SSH" depends on what came of it: if that is known, now;
    /// if not, when the core says it (see `keygen_ended`). Says whether
    /// the page is to be shown now.
    pub(super) fn keygen_pane_gone(&mut self, pane: PaneId) -> bool {
        let Some(keygen) = self.keygens.get_mut(&pane) else {
            return false;
        };
        if keygen.made {
            let back = keygen.from_page;
            self.keygens.remove(&pane);
            return back;
        }
        if keygen.from_page {
            // Only for going back: nothing else asks for it any more.
            keygen.gone = true;
        } else {
            self.keygens.remove(&pane);
        }
        false
    }

    /// What a pane in which `ssh-keygen` makes a key is called, while it
    /// runs: the program and the name of the key. Not a name of the pane:
    /// nothing of it is kept.
    pub(super) fn keygen_caption(&self, pane: PaneId) -> Option<String> {
        let keygen = self.keygens.get(&pane).filter(|keygen| !keygen.gone)?;
        Some(t!("ssh_keys.keygen_pane", name = keygen.name).into_owned())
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
                    Response::Error { code, message } => {
                        let reason = crate::refusal::reason(code, &message);
                        this.notice =
                            Some(t!("ssh_keys.not_deleted", reason = reason).into_owned());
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
        self.keygen_retry.as_ref().map(|retry| retry.name.as_str())
    }

    /// What the button says that switches the profile of the pane's host
    /// to the key the user did something with: the key and the profile by
    /// their names. `None` while there is nothing to switch.
    pub fn key_switch_offer(&self) -> Option<String> {
        let picker = self.key_picker.as_ref()?;
        let used = picker.used.as_ref()?;
        let key = picker.keys.iter().find(|key| key.id == *used)?;
        let profile = self
            .pane_profiles
            .get(&picker.pane)
            .and_then(|profile| self.profiles.iter().find(|known| known.id == *profile))?;
        Some(switch_offer_words(
            &key.name,
            &profile.label(),
            &rust_i18n::locale(),
        ))
    }

    /// The bar of the pane menu, or the bar that offers to make a key on
    /// the hardware key without the PIN on every use.
    pub(super) fn ssh_key_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        if let Some(retry) = self.keygen_retry.clone() {
            return Some(self.keygen_retry_bar(retry, cx));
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
            // The three buttons of a key belong together: they stand as one
            // group, beside the words where there is room and under them
            // where there is not. Only where the group alone is wider than
            // the bar do its buttons go under each other, each whole.
            // Of an entry the core could not hold against the vault there is
            // nothing to write or copy: the words say why instead.
            let unchecked = key.command().is_none();
            if let Some(why) = key_standing_text(key.standing).filter(|_| unchecked) {
                rows = rows.child(
                    div()
                        .debug_selector(move || format!("key-picker-{index}"))
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_y(theme::m(theme::PAD_SMALL))
                        .child(div().min_w_0().child(words))
                        .child(
                            div()
                                .debug_selector(move || format!("key-picker-standing-{index}"))
                                .min_w_0()
                                .child(why),
                        ),
                );
                continue;
            }
            let buttons = div()
                .debug_selector(move || format!("key-picker-buttons-{index}"))
                .flex_none()
                .max_w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(theme::m(theme::PAD_SMALL))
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
                        cx.listener(move |this, _, _, cx| this.copy_key_text(&command, true, cx)),
                    ),
                )
                .child(
                    bar_button(
                        format!("key-picker-public-{index}"),
                        t!("ssh_keys.copy_public").into_owned(),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| this.copy_key_text(&public, false, cx)),
                    ),
                );
            // The words of the key take the room the buttons leave, and
            // wrap within it; a fingerprint is long.
            let text = div()
                .debug_selector(move || format!("key-picker-words-{index}"))
                .flex_grow(1.)
                .flex_shrink(1.)
                .flex_basis(theme::m(KEY_WORDS_MIN))
                .min_w_0()
                .child(words);
            rows = rows.child(
                div()
                    .debug_selector(move || format!("key-picker-{index}"))
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(theme::m(theme::PAD))
                    .gap_y(theme::m(theme::PAD_SMALL))
                    .child(text)
                    .child(buttons),
            );
        }
        // After a key was used: switch the profile of the pane's host to it,
        // both named on the button.
        let offer = self.key_switch_offer().map(|words| {
            div()
                .flex()
                .child(bar_button("key-picker-switch".into(), words).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.switch_profile_to_key(window, cx)),
                ))
        });
        let close = bar_button("key-picker-close".into(), t!("ssh_keys.close").into_owned())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close_key_picker(cx)),
            );
        // The title with the way out beside it, then the keys over the whole
        // width of the bar, then what comes next.
        let head = div()
            .flex()
            .items_start()
            .gap(theme::m(theme::PAD))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(t!("ssh_keys.picker_title", pane = picker.pane.0).into_owned()),
            )
            .child(close);
        Some(
            bar().debug_selector(|| "key-picker".into()).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(theme::m(theme::PAD_SMALL))
                    .child(head)
                    .child(rows)
                    .children(offer),
            ),
        )
    }

    /// The hardware key refused `verify-required`: said in Mimir's words,
    /// with the offer to make the key with touch alone, and the way out.
    fn keygen_retry_bar(&self, asked: Keygen, cx: &mut Context<Self>) -> Div {
        let retry = bar_button(
            "keygen-without-pin".into(),
            t!("ssh_keys.without_pin").into_owned(),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                this.make_hardware_key(asked.name.clone(), false, asked.from_page, window, cx)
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

/// The words of the offer to switch a profile to a key, in `locale`: which
/// key, for which profile ("Use laptop for Agent VM").
pub fn switch_offer_words(key: &str, profile: &str, locale: &str) -> String {
    t!(
        "ssh_keys.switch_profile",
        key = key,
        profile = profile,
        locale = locale
    )
    .into_owned()
}

/// What the window says once the profile was switched, in `locale`: which
/// profile logs in with which key from now on, and that the login is
/// tested once the command of the key ran on the host.
pub fn switched_words(key: &str, profile: &str, locale: &str) -> String {
    t!(
        "ssh_keys.switched",
        key = key,
        profile = profile,
        locale = locale
    )
    .into_owned()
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
