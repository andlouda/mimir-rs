//! The record of what the agents did, as the window shows it ("Aufzeichnung
//! der Agenten" in docs/SPEC.md): the page "Verlauf" for a pane or a host,
//! the level of the record chosen on the page "Hooks", and the quiet tag of
//! a pane whose record holds prompts.
//!
//! The window decides nothing about the record: it asks the core
//! (`ReadRecord`, `RecordStatus`), hands on the user's choice of a level
//! (the profile of a host is saved, the level of this machine goes to the
//! core) and the user's yes to a deletion (`DeleteRecord`), and shows what
//! the core answers.

use gpui::{prelude::*, Context, Entity, Focusable, Subscription, Window};
use mimir_proto::{
    ErrorCode, PaneId, RecordLevel, RecordScope, RecordShownInfo, Request, Response, UiResponse,
};

use super::{ShowRecord, Workspace};
use crate::record_page::{
    RecordFor, RecordKept, RecordPage, RecordPageEvent, RecordSeal, RecordState, MOST_ENTRIES,
};
use crate::ssh_page::SshPage;
use crate::vault_content::{Holder, HoldsVaultContent, VaultClipboard};
use crate::vault_page::VaultPage;

/// What the core is asked for, for what the page shows.
fn scope_of(of: &RecordFor) -> RecordScope {
    match of {
        RecordFor::Pane { pane, .. } => RecordScope::Pane { pane: *pane },
        RecordFor::Host { profile, .. } => RecordScope::Host {
            profile: profile.clone(),
        },
    }
}

impl Workspace {
    /// The page "Verlauf" while it stands in the place of the panes.
    pub fn record_page(&self) -> Option<&gpui::Entity<RecordPage>> {
        self.record.as_ref().map(|(page, _)| page)
    }

    /// The level of the record of this machine, as the core said it last.
    pub fn record_local(&self) -> RecordLevel {
        self.record_local
    }

    /// Shows the record of a pane or a host in the place of the panes, and
    /// asks the core for it.
    pub(super) fn show_record(
        &mut self,
        of: RecordFor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings = None;
        self.ai = None;
        self.vault = None;
        self.hooks = None;
        self.overview = None;
        self.known_hosts = None;
        self.past.page = None;
        self.ssh_shown = false;
        self.audit_shown = false;
        let state = RecordState::empty(of);
        match &self.record {
            Some((page, _)) => {
                page.update(cx, |page, cx| page.set_state(state, cx));
            }
            None => {
                let page = cx.new(|cx| RecordPage::new(state, cx));
                let events = cx.subscribe_in(
                    &page,
                    window,
                    |this, _, event: &RecordPageEvent, window, cx| match event {
                        RecordPageEvent::Closed => this.close_settings(window, cx),
                        RecordPageEvent::RefreshRequested => this.read_record(cx),
                        RecordPageEvent::DeleteRequested(of) => this.delete_record(of.clone(), cx),
                        RecordPageEvent::SealPlainRequested => {
                            this.plain_record(Request::SealPlainRecord {}, cx)
                        }
                        RecordPageEvent::RemovePlainRequested => {
                            this.plain_record(Request::RemovePlainRecord {}, cx)
                        }
                        RecordPageEvent::VaultRequested => this.show_vault(window, cx),
                        RecordPageEvent::Copied => this.remember_copied_record(cx),
                    },
                );
                self.record = Some((page, events));
            }
        }
        self.tell_open_page(cx);
        self.drag = None;
        self.hovered = None;
        if let Some((page, _)) = &self.record {
            page.focus_handle(cx).focus(window, cx);
        }
        self.read_record(cx);
        cx.notify();
    }

    /// The record of a pane, named as the sidebar names it.
    pub(super) fn show_pane_record(
        &mut self,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let of = self.pane_record_for(pane);
        self.show_record(of, window, cx);
    }

    /// What the page "Verlauf" is for a pane: its name as the sidebar shows
    /// it, and its digit where the sidebar gives it one (its place in the
    /// order of the sidebar, 1 to 9), never its internal number.
    pub fn pane_record_for(&self, pane: PaneId) -> RecordFor {
        let name = self
            .shown_labels
            .get(&pane)
            .cloned()
            .or_else(|| self.pane_label(pane))
            .unwrap_or_default();
        let digit = self
            .panes_in_order()
            .iter()
            .position(|other| *other == pane)
            .and_then(|at| u8::try_from(at + 1).ok())
            .filter(|digit| *digit <= 9);
        RecordFor::Pane { pane, name, digit }
    }

    /// Ctrl+Shift+H: the record of the active pane, from wherever the
    /// keyboard is in the window. Nothing without an active pane.
    pub(super) fn show_active_record(
        &mut self,
        _: &ShowRecord,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = self.active.filter(|pane| self.panes.contains_key(pane)) {
            self.show_pane_record(pane, window, cx);
        }
    }

    /// The record of the host of a profile, or of this machine.
    pub(super) fn show_host_record(
        &mut self,
        profile: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = match &profile {
            Some(id) => self
                .profiles
                .iter()
                .find(|known| known.id == *id)
                .map_or_else(|| id.clone(), |known| known.label()),
            None => String::new(),
        };
        self.show_record(RecordFor::Host { profile, label }, window, cx);
    }

    /// The level that holds for what the page shows: that of the profile
    /// of the pane's host or of the host, or that of this machine.
    fn level_for(&self, of: &RecordFor) -> Option<RecordLevel> {
        let profile = match of {
            RecordFor::Pane { pane, .. } => self.pane_profiles.get(pane).cloned(),
            RecordFor::Host { profile, .. } => profile.clone(),
        };
        match profile {
            Some(id) => self
                .profiles
                .iter()
                .find(|known| known.id == id)
                .map(|known| known.records()),
            None => Some(self.record_local),
        }
    }

    /// Whether what the page shows is of this machine, whose hooks are in the
    /// settings files the window reads.
    fn is_of_this_machine(&self, of: &RecordFor) -> bool {
        match of {
            RecordFor::Pane { pane, .. } => !self.pane_profiles.contains_key(pane),
            RecordFor::Host { profile, .. } => profile.is_none(),
        }
    }

    /// Asks the core for the record the page shows, and where it lies, and
    /// hands both to the page.
    pub(super) fn read_record(&mut self, cx: &mut Context<Self>) {
        let Some((page, _)) = &self.record else {
            return;
        };
        let of = page.read(cx).state().of.clone();
        let deleted = page.read(cx).state().deleted;
        let level = self.level_for(&of);
        let locks = self.vault_locks;
        let read = self.client.send(Request::ReadRecord {
            scope: scope_of(&of),
            most: MOST_ENTRIES,
            for_client: false,
        });
        let status = self.client.send(Request::RecordStatus {});
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let status = status.await;
            let _ = this.update(cx, |this, cx| {
                // Asked for before the vault was locked: what it gives may
                // have been opened with the vault, and the lock read the
                // page again already.
                if this.vault_locked_since(locks) {
                    return;
                }
                let mut state = RecordState::empty(of.clone());
                state.level = level;
                state.deleted = deleted;
                if let Response::RecordStatus { status } = &status {
                    state.place = status.place.clone().map(Into::into);
                    state.seal = RecordSeal {
                        vault: status.encrypted,
                        sealing: status.sealing,
                        key_check: status.key_check,
                        waiting: status.waiting,
                        lost: status.lost,
                        plain_files: status.plain_files,
                        plain_bytes: status.plain_bytes,
                        plain_oldest: status.plain_oldest_ms,
                        plain_newest: status.plain_newest_ms,
                    };
                    state.kept = RecordKept::of(status, &of);
                    this.set_record_standing(status, cx);
                    if matches!(of, RecordFor::Host { profile: None, .. }) {
                        state.level = Some(status.local);
                    }
                }
                state.level_waits = this.is_of_this_machine(&of)
                    && state.level.is_some_and(|level| {
                        crate::hooks_page::local_record_waits(&this.hooks_setup, level)
                    });
                match read {
                    Response::Record {
                        entries,
                        complete,
                        damaged,
                        ..
                    } => {
                        state.entries = entries;
                        state.complete = complete;
                        state.damaged = damaged;
                    }
                    // Sealed with the vault, and the vault is not open: the
                    // page says so in its own words.
                    Response::Error {
                        code: ErrorCode::Locked,
                        ..
                    } => state.locked = true,
                    Response::Error { message, .. } => state.unavailable = Some(message),
                    _ => state.unavailable = Some(String::new()),
                }
                if let Some((page, _)) = &this.record {
                    // Only for the record the page still shows.
                    if page.read(cx).state().of == of {
                        let now = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(0));
                        page.update(cx, |page, cx| {
                            page.set_now(now, cx);
                            page.set_state(state, cx);
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// THE list of what holds content of the vault in this window: every
    /// holder that is there now. Whoever adds a page or a field for such
    /// content adds it here (`tests/vault_holders.rs` asks for it), and
    /// nothing else has to be thought of at a lock.
    fn vault_holders(&self) -> Vec<Box<dyn Holder>> {
        fn shown<P: HoldsVaultContent>(
            page: &Option<(Entity<P>, Subscription)>,
        ) -> Option<Box<dyn Holder>> {
            let (page, _) = page.as_ref()?;
            Some(Box::new(page.clone()))
        }
        let clipboard: Entity<VaultClipboard> = self.vault_clipboard.clone();
        let mut holders: Vec<Box<dyn Holder>> = vec![Box::new(clipboard)];
        holders.extend(shown::<RecordPage>(&self.record));
        holders.extend(shown::<VaultPage>(&self.vault));
        holders.extend(shown::<SshPage>(&self.ssh));
        holders
    }

    /// The vault was locked (finding M9 of the third review): what the
    /// window shows or holds that came out of it goes at once, wherever it
    /// is ([`Workspace::vault_holders`]). A read of the record still on its
    /// way is dropped ([`Workspace::read_record`]), and the page "Verlauf"
    /// is read again: sealed with the vault, it says now that the vault is
    /// locked. So does the list of the messages the user closed, which may
    /// name hosts. `true` if secrets the user had typed went with it.
    ///
    /// Called where `Event::VaultLocked` is taken, and where
    /// `Event::CoreFailed` is (finding R1 of the seventh review), and nowhere
    /// else.
    pub(super) fn forget_what_the_vault_gave(&mut self, cx: &mut Context<Self>) -> bool {
        self.vault_locks = self.vault_locks.wrapping_add(1);
        let mut typed_went = false;
        for holder in self.vault_holders() {
            typed_went |= holder.tell_locked(cx);
        }
        crate::closing::forget(cx);
        self.read_record(cx);
        typed_went
    }

    /// Test only: the holders of the list that are there now, by name, and
    /// whether each holds anything of the vault.
    pub fn vault_holders_for_test(&self, cx: &gpui::App) -> Vec<(&'static str, bool)> {
        self.vault_holders()
            .iter()
            .map(|holder| (holder.name(), holder.holds(cx)))
            .collect()
    }

    /// "Copy the list" on the page "Verlauf": if what it shows is sealed
    /// with the vault, the window remembers what went onto the clipboard,
    /// so that the next lock can take it away again.
    fn remember_copied_record(&mut self, cx: &mut Context<Self>) {
        let Some((page, _)) = &self.record else {
            return;
        };
        let page = page.read(cx);
        let copied = page.state().seal.vault.then(|| page.copy_text());
        self.vault_clipboard
            .update(cx, |clipboard, _| clipboard.remember(copied));
    }

    /// Whether a lock of the vault came since `locks`
    /// ([`Workspace::forget_what_the_vault_gave`]).
    pub(super) fn vault_locked_since(&self, locks: u64) -> bool {
        self.vault_locks != locks
    }

    /// The user's yes to deleting a record: the core deletes it, writes the
    /// log first, and the page reads again.
    pub(super) fn delete_record(&mut self, of: RecordFor, cx: &mut Context<Self>) {
        let deleted = self.client.send(Request::DeleteRecord {
            scope: scope_of(&of),
        });
        cx.spawn(async move |this, cx| {
            let answer = deleted.await;
            let _ = this.update(cx, |this, cx| {
                if let Some((page, _)) = &this.record {
                    let mut state = page.read(cx).state().clone();
                    match answer {
                        Response::RecordDeleted { files } => {
                            state.deleted = Some(files);
                            state.entries.clear();
                        }
                        Response::Error { message, .. } => state.unavailable = Some(message),
                        _ => {}
                    }
                    page.update(cx, |page, cx| page.set_state(state, cx));
                }
                this.read_record(cx);
            });
        })
        .detach();
    }

    /// The owner's choice about the plain record of before the seal: the
    /// core seals or removes it (the log first), and the page reads again.
    fn plain_record(&mut self, request: Request, cx: &mut Context<Self>) {
        let done = self.client.send(request);
        cx.spawn(async move |this, cx| {
            let answer = done.await;
            let _ = this.update(cx, |this, cx| {
                if let (Response::Error { message, .. }, Some((page, _))) = (&answer, &this.record)
                {
                    let mut state = page.read(cx).state().clone();
                    state.unavailable = Some(message.clone());
                    page.update(cx, |page, cx| page.set_state(state, cx));
                    cx.notify();
                    return;
                }
                this.read_record(cx);
            });
        })
        .detach();
    }

    /// The level of this machine as the core said it: the page "Hooks"
    /// shows it and the panes of this machine are tagged by it.
    pub(super) fn set_record_local(&mut self, level: RecordLevel, cx: &mut Context<Self>) {
        if self.record_local != level {
            self.record_local = level;
            self.update_sidebar(cx);
        }
        if let Some((page, _)) = &self.hooks {
            page.update(cx, |page, cx| page.set_record_level(level, cx));
        }
    }

    /// The same with what the store says of the level where the core does
    /// not follow it (`RecordStatus::local_stored`): the page "Hooks" says
    /// that the stored level is not the user's.
    pub(super) fn set_record_standing(
        &mut self,
        status: &mimir_proto::RecordStatus,
        cx: &mut Context<Self>,
    ) {
        self.set_record_local(status.local, cx);
        self.record_stored = status.local_stored;
        if let Some((page, _)) = &self.hooks {
            let stored = status.local_stored;
            page.update(cx, |page, cx| page.set_record_stored(stored, cx));
        }
    }

    /// Asks the core how the record stands, for the level of this machine.
    pub(super) fn ask_record_status(&mut self, cx: &mut Context<Self>) {
        let status = self.client.send(Request::RecordStatus {});
        cx.spawn(async move |this, cx| {
            if let Response::RecordStatus { status } = status.await {
                let _ = this.update(cx, |this, cx| {
                    this.set_record_standing(&status, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// The user chose a level of the record on the page "Hooks": for a host
    /// its profile is saved with it, for this machine the core keeps it.
    pub(super) fn choose_record_level(
        &mut self,
        profile: Option<String>,
        level: RecordLevel,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = profile else {
            let set = self.client.send(Request::SetLocalRecordLevel { level });
            cx.spawn(async move |this, cx| {
                if let Response::RecordStatus { status } = set.await {
                    let _ = this.update(cx, |this, cx| {
                        this.set_record_standing(&status, cx);
                        cx.notify();
                    });
                }
            })
            .detach();
            return;
        };
        let Some(known) = self.profiles.iter().find(|known| known.id == id) else {
            return;
        };
        let mut profile = known.clone();
        profile.hooks_record = level;
        let saved = self.client.send(Request::SaveProfile {
            profile: Box::new(profile),
        });
        cx.spawn(async move |this, cx| {
            if let Response::ProfileSaved { profile } = saved.await {
                let _ = this.update(cx, |this, cx| {
                    if let Some(known) = this
                        .profiles
                        .iter_mut()
                        .find(|known| known.id == profile.id)
                    {
                        *known = *profile;
                    }
                    this.tell_host_hooks(cx);
                    this.update_sidebar(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Whether the record of the agent of a pane holds its prompts and
    /// answers: where its hooks report at the level of prompts.
    pub(super) fn records_prompts(&self, pane: PaneId) -> bool {
        match self.pane_profiles.get(&pane) {
            Some(id) => self
                .profiles
                .iter()
                .find(|known| known.id == *id)
                .is_some_and(|known| {
                    known.reports_hooks() && known.hooks_record == RecordLevel::Prompts
                }),
            None => {
                self.record_local == RecordLevel::Prompts
                    && self.host_hooks.local_hooks() == Some(true)
            }
        }
    }

    /// Test only: shows the record of a pane or a host, as the agent panel
    /// and the page "Hooks" lead there.
    pub fn show_record_for_test(
        &mut self,
        pane: Option<PaneId>,
        profile: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match pane {
            Some(pane) => self.show_pane_record(pane, window, cx),
            None => self.show_host_record(profile, window, cx),
        }
    }

    /// Test only: what a click on an action of the page "Verlauf" does.
    /// False without the page or for a name it does not know.
    pub fn press_on_record_for_test(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((page, _)) = &self.record else {
            return false;
        };
        page.update(cx, |page, cx| page.press_for_test(name, window, cx))
    }

    /// Test only: what the page "Verlauf" shows, in counts and fixed words:
    /// nothing an agent said, no command, no path.
    pub fn record_shown(&self, cx: &gpui::App) -> UiResponse {
        let info = self.record.as_ref().map(|(page, _)| {
            let page = page.read(cx);
            let state = page.state();
            let count = |test: fn(&str) -> bool| {
                u32::try_from(
                    state
                        .entries
                        .iter()
                        .filter(|entry| test(entry.event.as_str()))
                        .count(),
                )
                .unwrap_or(u32::MAX)
            };
            RecordShownInfo {
                of: match &state.of {
                    RecordFor::Pane { .. } => "pane".to_owned(),
                    RecordFor::Host { profile: None, .. } => "local".to_owned(),
                    RecordFor::Host { .. } => "host".to_owned(),
                },
                entries: u32::try_from(state.entries.len()).unwrap_or(u32::MAX),
                rows: u32::try_from(page.rows().len()).unwrap_or(u32::MAX),
                tools: count(|event| event.starts_with("PostToolUse")),
                checks: count(|event| event == "Check"),
                from_host: u32::try_from(
                    state.entries.iter().filter(|entry| entry.from_host).count(),
                )
                .unwrap_or(u32::MAX),
                delete_asked: page.delete_asked(),
                deleted: state.deleted,
                unavailable: state.unavailable.is_some(),
            }
        });
        UiResponse::RecordShown { record: info }
    }
}
