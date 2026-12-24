//! The jump hosts in the editor of a profile (`docs/SPEC.md`, "Ketten von
//! Jump Hosts"): a list in the order of the way, one row for each, to add,
//! remove and move them, and under it the fields of the one that is open.
//!
//! There is one set of fields. It holds the open hop; what the others hold
//! is in the draft ([`HopDraft`]), and a password or passphrase that was
//! typed for one of them is kept apart from it, in the form that is wiped
//! (`SshPage::hop_secrets`), by the place of the hop for its secret. That
//! place goes with the hop when it is moved, so a secret never comes to
//! another hop with it.

use gpui::{prelude::*, AnyElement, App, Context, Window};
use mimir_proto::ssh::{
    HopPart, SshAuth, SshField, SshFieldProblem, SshJump, SshProblem, SshProfile, MAX_JUMPS,
    MAX_JUMP_SLOT, SSH_PORT,
};
use mimir_proto::{SecretSlot, SecretText};
use rust_i18n::t;

use super::{
    address, bare_block, beside_labels, block, choice_mark, parse_port, problem_text, prose, Act,
    Button, Draft, Input, SshPage, Stop,
};
use crate::page::{self, Tone};
use crate::theme::{m, PAD, PAD_SMALL};

/// A jump host as the editor has it: the port is still text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HopDraft {
    pub(super) host: String,
    pub(super) port: String,
    pub(super) user: String,
    pub(super) auth: SshAuth,
    pub(super) key_path: String,
    /// The place of its secret ([`SshJump::slot`]): what tells one hop of
    /// the editor from another, wherever it stands.
    pub(super) slot: u8,
}

impl HopDraft {
    fn of(jump: &SshJump) -> Self {
        Self {
            host: jump.host.clone(),
            port: jump.port.to_string(),
            user: jump.user.clone(),
            auth: jump.auth,
            key_path: jump.key_path.clone(),
            slot: jump.slot,
        }
    }

    fn new(slot: u8) -> Self {
        Self::of(&SshJump {
            slot,
            ..SshJump::default()
        })
    }
}

/// The hops of a profile for the editor: never none, so that switching the
/// jump hosts on shows the fields of a first one. `slot` is its place.
pub(super) fn hops_of(profile: &SshProfile, slot: u8) -> Vec<HopDraft> {
    if profile.jumps.is_empty() {
        return vec![HopDraft::new(slot)];
    }
    profile.jumps.iter().map(HopDraft::of).collect()
}

/// Something done with a jump host of the editor. It names the hop by its
/// place for a secret and never by where it stands: a click may be older
/// than the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum HopAct {
    /// Shows its fields.
    Open(u8),
    /// One nearer to this machine.
    Up(u8),
    /// One nearer to the host.
    Down(u8),
    Remove(u8),
    /// A new one, the last before the host.
    Add,
    /// Shows or hides the profiles whose host can be taken over.
    Profiles,
    /// Copies host, port and user of the saved profile with this id into
    /// the fields. Nothing links the two after that.
    TakeProfile(String),
}

impl SshPage {
    /// The first place for a secret that no hop of the editor has, no hop
    /// of the profile as it was saved had, and no kept secret is in: a new
    /// hop never finds the secret of another one.
    fn free_slot(&self, draft: Option<&Draft>, saved: &SshProfile) -> u8 {
        let taken = |slot: u8| {
            draft.is_some_and(|draft| draft.hops.iter().any(|hop| hop.slot == slot))
                || saved.jumps.iter().any(|jump| jump.slot == slot)
        };
        let kept = |slot: u8| {
            !saved.id.is_empty()
                && self
                    .kept
                    .iter()
                    .any(|kept| kept.id == saved.id && kept.slot.jump() == Some(slot))
        };
        (1..=MAX_JUMP_SLOT)
            .find(|slot| !taken(*slot) && !kept(*slot))
            // More kept secrets than a profile can have: the core empties
            // the place of a hop that is gone at the save.
            .or_else(|| (1..=MAX_JUMP_SLOT).find(|slot| !taken(*slot)))
            .unwrap_or(MAX_JUMP_SLOT)
    }

    /// The place for the first hop of a profile that has none.
    pub(super) fn first_slot(&self, saved: &SshProfile) -> u8 {
        self.free_slot(None, saved)
    }

    /// The hops as they are now: what the fields hold is that of the open
    /// one.
    pub(super) fn current_hops(&self, draft: &Draft, cx: &App) -> Vec<HopDraft> {
        let mut hops = draft.hops.clone();
        if let Some(open) = hops.get_mut(draft.hop) {
            open.host = self.text(Input::JumpHost, cx);
            open.port = self.text(Input::JumpPort, cx);
            open.user = self.text(Input::JumpUser, cx);
            open.key_path = self.text(Input::JumpKeyPath, cx);
            open.auth = draft.jump_auth;
        }
        hops
    }

    /// The jump hosts Save would send. A port that is no number is a
    /// problem of its hop.
    pub(super) fn build_hops(
        &self,
        draft: &Draft,
        problems: &mut Vec<SshFieldProblem>,
        cx: &App,
    ) -> Vec<SshJump> {
        if !draft.jump {
            return Vec::new();
        }
        let hops = self.current_hops(draft, cx).into_iter().enumerate();
        hops.map(|(index, hop)| SshJump {
            host: hop.host,
            port: parse_port(&hop.port).unwrap_or_else(|problem| {
                let field = SshField::of_hop(index + 1, HopPart::Port);
                problems.push(SshFieldProblem { field, problem });
                SSH_PORT
            }),
            user: hop.user,
            auth: hop.auth,
            key_path: hop.key_path,
            slot: hop.slot,
        })
        .collect()
    }

    /// The secrets typed for the jump hosts, each with the place of its hop.
    pub(super) fn typed_hop_secrets(
        &self,
        draft: &Draft,
        cx: &App,
    ) -> Vec<(SecretSlot, SecretText)> {
        if !draft.jump {
            return Vec::new();
        }
        let hops = draft.hops.iter().enumerate();
        hops.filter_map(|(index, hop)| {
            let typed = if index == draft.hop {
                self.typed_secret(true, draft.jump_auth, cx)
            } else {
                let kept = self.hop_secrets.iter().find(|(slot, _)| *slot == hop.slot);
                kept.map(|(_, secret)| secret.clone())
            };
            Some((SecretSlot::of_jump(hop.slot), typed?))
        })
        .collect()
    }

    /// Whether saving would forget the secret that is kept for the target
    /// or for the open hop: the fields name another host, user or port than
    /// the profile had there when it was opened (decision of the owner of
    /// 24 December 2026; the core forgets it at the save, or does not save
    /// where it cannot, `mimir_core::hop_secrets`). The form says so before
    /// the user saves.
    pub(super) fn forgets_on_save(&self, jump: bool, cx: &App) -> bool {
        let Some(editor) = self.editor.as_ref() else {
            return false;
        };
        if self.keeps(jump).is_none() {
            return false;
        }
        if let Some(slot) = self.slot_of(jump).jump() {
            let hops = self.current_hops(&editor.draft, cx);
            let open = hops.iter().find(|hop| hop.slot == slot);
            return open.is_some_and(|hop| self.hop_leads_elsewhere(hop, cx));
        }
        let typed = |input: Input| self.text(input, cx).trim().to_owned();
        let opened = &editor.opened;
        let was = (
            opened.host.clone(),
            opened.user.clone(),
            opened.port.to_string(),
        );
        was != (typed(Input::Host), typed(Input::User), typed(Input::Port))
    }

    /// The same for a hop whose fields are not on the page: its row says it.
    /// The user may have changed the hop and gone on to another, or have
    /// changed the user of the target, which a hop without one of its own
    /// is reached as.
    fn hop_forgets(&self, hop: &HopDraft, cx: &App) -> bool {
        let Some(editor) = self.editor.as_ref() else {
            return false;
        };
        let slot = SecretSlot::of_jump(hop.slot);
        let mut kept = self.kept.iter();
        !editor.draft.id.is_empty()
            && kept.any(|kept| kept.id == editor.draft.id && kept.slot == slot)
            && self.hop_leads_elsewhere(hop, cx)
    }

    /// Whether a hop of the editor names another host, user or port than the
    /// hop with its place for a secret did when the editor opened. `false`
    /// for one that was not there then.
    fn hop_leads_elsewhere(&self, hop: &HopDraft, cx: &App) -> bool {
        let Some(editor) = self.editor.as_ref() else {
            return false;
        };
        let opened = &editor.opened;
        let Some(before) = opened.jumps.iter().find(|jump| jump.slot == hop.slot) else {
            return false;
        };
        let was = before.way_hop(&opened.user);
        // A hop without a user of its own is reached as the user of the
        // target, as it was saved and as it is typed.
        let user = match hop.user.trim() {
            "" => self.text(Input::User, cx).trim().to_owned(),
            own => own.to_owned(),
        };
        let now = (hop.host.trim(), user.as_str(), hop.port.trim());
        now != (
            was.host.as_str(),
            was.user.as_str(),
            was.port.to_string().as_str(),
        )
    }

    /// The place of the secret of the target or of the open hop.
    pub(super) fn slot_of(&self, jump: bool) -> SecretSlot {
        let open = self.editor.as_ref().filter(|_| jump).and_then(|editor| {
            let hop = editor.draft.hops.get(editor.draft.hop)?;
            Some(SecretSlot::of_jump(hop.slot))
        });
        open.unwrap_or(SecretSlot::Login)
    }

    /// The field of a profile an input fills now: the inputs of a jump host
    /// are those of the open one.
    pub(super) fn field_of(&self, input: Input) -> Option<SshField> {
        let field = input.field()?;
        let open = self.editor.as_ref().map_or(0, |editor| editor.draft.hop);
        Some(match field.hop() {
            Some((_, part)) => SshField::of_hop(open + 1, part),
            None => field,
        })
    }

    /// The input that shows this field now; `None` for one of a hop that is
    /// not open, and for one that is not on the page.
    pub(super) fn input_showing(&self, field: SshField) -> Option<Input> {
        Input::of(field).filter(|input| self.shows(*input) && self.field_of(*input) == Some(field))
    }

    /// Writes the fields down in the draft before they show another hop.
    fn put_hop_away(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        let hops = self.current_hops(&editor.draft, cx);
        let auth = editor.draft.jump_auth;
        if let Some(slot) = hops.get(editor.draft.hop).map(|hop| hop.slot) {
            let typed = self.typed_secret(true, auth, cx);
            self.hop_secrets.retain(|(known, _)| *known != slot);
            self.hop_secrets.extend(typed.map(|typed| (slot, typed)));
        }
        if let Some(editor) = &mut self.editor {
            editor.draft.hops = hops;
        }
    }

    /// Shows the hop at this place in the fields. What they held before has
    /// to be put away.
    fn show_hop(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let Some(hop) = editor.draft.hops.get(index).cloned() else {
            return;
        };
        editor.draft.hop = index;
        editor.draft.jump_auth = hop.auth;
        editor.picking_hop = false;
        if editor.choosing == Some(true) {
            editor.choosing = None;
        }
        for (input, text) in [
            (Input::JumpHost, hop.host.as_str()),
            (Input::JumpPort, hop.port.as_str()),
            (Input::JumpUser, hop.user.as_str()),
            (Input::JumpKeyPath, hop.key_path.as_str()),
            (Input::JumpPassphrase, ""),
            (Input::JumpPassword, ""),
        ] {
            self.field(input)
                .update(cx, |field, cx| field.set_text(text, cx));
        }
        let typed = self
            .hop_secrets
            .iter()
            .position(|(slot, _)| *slot == hop.slot)
            .map(|at| self.hop_secrets.remove(at).1);
        if let (Some(typed), Some(input)) = (typed, Input::secret_of(true, hop.auth)) {
            self.field(input)
                .update(cx, |field, cx| field.set_text(typed.expose(), cx));
        }
        self.set_secret_placeholders(cx);
        cx.notify();
    }

    /// Opens the hop the first problem is about, if no field that is on the
    /// page shows one.
    pub(super) fn show_hop_with_problem(&mut self, cx: &mut Context<Self>) {
        if self.first_problem().is_some() {
            return;
        }
        let hop = self.editor.as_ref().and_then(|editor| {
            let mut problems = editor.problems.iter();
            problems.find_map(|problem| problem.field.hop())
        });
        if let Some((number, _)) = hop {
            self.put_hop_away(cx);
            self.show_hop(number.saturating_sub(1), cx);
        }
    }

    /// The words for a problem no field on the page shows: with the hop it
    /// is about, where it is about one.
    pub(super) fn hidden_problem_text(problem: SshFieldProblem) -> String {
        match problem.field.hop() {
            Some((number, _)) if !matches!(problem.problem, SshProblem::TooMany { .. }) => {
                let hop = t!("ssh.hop_named", number = number);
                format!("{hop}: {}", problem_text(problem))
            }
            _ => problem_text(problem),
        }
    }

    pub(super) fn act_on_hop(&mut self, act: HopAct, window: &mut Window, cx: &mut Context<Self>) {
        if let HopAct::Profiles = act {
            if let Some(editor) = &mut self.editor {
                editor.picking_hop = !editor.picking_hop;
            }
            return;
        }
        if let HopAct::TakeProfile(id) = &act {
            self.take_profile(id, window, cx);
            return;
        }
        self.put_hop_away(cx);
        let slot = match &act {
            HopAct::Add => {
                let slot = self
                    .editor
                    .as_ref()
                    .map(|editor| self.free_slot(Some(&editor.draft), &editor.opened));
                slot.unwrap_or(MAX_JUMP_SLOT)
            }
            HopAct::Open(slot) | HopAct::Up(slot) | HopAct::Down(slot) | HopAct::Remove(slot) => {
                *slot
            }
            HopAct::Profiles | HopAct::TakeProfile(_) => return,
        };
        let Some(editor) = &mut self.editor else {
            return;
        };
        let hops = &mut editor.draft.hops;
        let at = hops.iter().position(|hop| hop.slot == slot);
        let open = match (&act, at) {
            (HopAct::Add, None) if hops.len() < MAX_JUMPS => {
                hops.push(HopDraft::new(slot));
                hops.len() - 1
            }
            (HopAct::Open(_), Some(at)) => at,
            (HopAct::Up(_), Some(at)) if at > 0 => {
                hops.swap(at, at - 1);
                at - 1
            }
            (HopAct::Down(_), Some(at)) if at + 1 < hops.len() => {
                hops.swap(at, at + 1);
                at + 1
            }
            // The last one goes with the switch.
            (HopAct::Remove(_), Some(at)) if hops.len() > 1 => {
                hops.remove(at);
                self.hop_secrets.retain(|(known, _)| *known != slot);
                at.min(hops.len() - 1)
            }
            // Nothing to do: the fields go on showing what they show.
            _ => editor.draft.hop,
        };
        if !matches!(act, HopAct::Open(_)) {
            // The numbers of the hops are others now: the core says anew
            // what is wrong with which.
            editor
                .problems
                .retain(|problem| problem.field.hop().is_none());
            editor.refused = false;
        }
        self.show_hop(open, cx);
        let stop = match act {
            HopAct::Add => Stop::Input(Input::JumpHost),
            _ => self
                .editor
                .as_ref()
                .and_then(|editor| editor.draft.hops.get(open))
                // With one hop left there are no rows.
                .filter(|_| self.has_rows())
                .map_or(Stop::Input(Input::JumpHost), |hop| Stop::Hop(hop.slot)),
        };
        self.focus_stop(stop, window, cx);
    }

    fn has_rows(&self) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|editor| editor.draft.hops.len() > 1)
    }

    /// Host, port and user of a saved profile into the fields of the open
    /// hop: a copy, as if typed.
    fn take_profile(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(from) = self.profiles.iter().find(|profile| profile.id == id) else {
            return;
        };
        let texts = [
            (Input::JumpHost, from.host.clone()),
            (Input::JumpPort, from.port.to_string()),
            (Input::JumpUser, from.user.clone()),
        ];
        for (input, text) in texts {
            self.field(input)
                .update(cx, |field, cx| field.set_text(text, cx));
            let filled = self.field_of(input);
            if let Some(editor) = &mut self.editor {
                editor
                    .problems
                    .retain(|problem| Some(problem.field) != filled);
            }
        }
        if let Some(editor) = &mut self.editor {
            editor.picking_hop = false;
            editor.refused = false;
        }
        self.focus_stop(Stop::Input(Input::JumpHost), window, cx);
    }

    /// The group of the jump hosts, under its switch: the way as one line,
    /// a row for each hop where there are several, the fields of the open
    /// one, and what makes a further one.
    pub(super) fn hop_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        draft: &Draft,
        choosing: Option<bool>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let hops = self.current_hops(draft, cx);
        let target = self.text(Input::Host, cx);
        let hosts = hops.iter().map(|hop| hop.host.as_str());
        let way = gpui::div()
            .debug_selector(|| "ssh-way".into())
            .child(crate::way::line(hosts.chain([target.as_str()])));
        self.push(blocks, block().mt(m(PAD_SMALL)).child(way));

        if hops.len() > 1 {
            for (index, hop) in hops.iter().enumerate() {
                let row = self.hop_row(index, hop, &hops, draft, window, cx);
                self.push(blocks, block().mt(m(PAD_SMALL)).child(row));
            }
            let open = t!("ssh.hop_named", number = draft.hop + 1).into_owned();
            let head = gpui::div()
                .debug_selector(|| "ssh-hop-open".into())
                .child(page::column_head(open));
            self.push(blocks, block().mt(m(PAD)).child(head));
        }

        self.plain_field(blocks, Input::JumpHost, t!("ssh.host").into_owned());
        self.plain_field(blocks, Input::JumpPort, t!("ssh.port").into_owned());
        self.plain_field(blocks, Input::JumpUser, t!("ssh.user").into_owned());
        self.login(blocks, true, draft, choosing, window, cx);
        let ways = prose(t!("ssh.hop_ways").into_owned())
            .px(m(PAD))
            .debug_selector(|| "ssh-hop-ways".into());
        self.push(blocks, bare_block().mt(m(PAD_SMALL)).child(ways));

        let mut actions = page::beside();
        if hops.len() < MAX_JUMPS {
            actions = actions.child(self.hop_button(
                Stop::AddHop,
                HopAct::Add,
                "ssh-hop-add".to_owned(),
                t!("ssh.hop_add").into_owned(),
                window,
                cx,
            ));
        }
        let others: Vec<(String, String)> = self
            .profiles
            .iter()
            .filter(|profile| profile.id != draft.id)
            .map(|profile| (profile.id.clone(), profile.label()))
            .collect();
        if !others.is_empty() {
            actions = actions.child(self.hop_button(
                Stop::HopProfiles,
                HopAct::Profiles,
                "ssh-hop-profiles".to_owned(),
                t!("ssh.hop_from_profile").into_owned(),
                window,
                cx,
            ));
        }
        self.push(blocks, block().mt(m(PAD)).child(actions));
        let picking = self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.picking_hop);
        if picking && !others.is_empty() {
            let mut list = page::beside();
            for (index, (id, label)) in others.into_iter().enumerate() {
                list = list.child(self.hop_button(
                    Stop::HopProfile(index),
                    HopAct::TakeProfile(id),
                    format!("ssh-hop-profile-{index}"),
                    crate::ai_page::as_data(&label),
                    window,
                    cx,
                ));
            }
            self.push(blocks, beside_labels(list).mt(m(PAD_SMALL)));
        }
    }

    /// One hop in the list: its number and where it leads, which opens it,
    /// then the actions that move and remove it, and under them what is
    /// wrong with it if its fields are not the ones that are shown.
    fn hop_row(
        &mut self,
        index: usize,
        hop: &HopDraft,
        hops: &[HopDraft],
        draft: &Draft,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (number, slot, open) = (index + 1, hop.slot, index == draft.hop);
        let user = if hop.user.is_empty() {
            self.text(Input::User, cx)
        } else {
            hop.user.clone()
        };
        let leads = if hop.host.trim().is_empty() {
            t!("ssh.way_unnamed").into_owned()
        } else {
            let port = parse_port(&hop.port).unwrap_or(SSH_PORT);
            crate::ai_page::as_data(&address(&user, &hop.host, port))
        };
        let name = self
            .hop_button(
                Stop::Hop(slot),
                HopAct::Open(slot),
                format!("ssh-hop-{number}"),
                format!("{number}  {leads}"),
                window,
                cx,
            )
            .min_w_0()
            .max_w_full();
        let mut row = page::beside().child(choice_mark(open)).child(name);
        let mut moves = Vec::new();
        if index > 0 {
            moves.push((Stop::HopUp(slot), HopAct::Up(slot), "up", t!("ssh.hop_up")));
        }
        if number < hops.len() {
            moves.push((
                Stop::HopDown(slot),
                HopAct::Down(slot),
                "down",
                t!("ssh.hop_down"),
            ));
        }
        moves.push((
            Stop::HopRemove(slot),
            HopAct::Remove(slot),
            "remove",
            t!("ssh.hop_remove"),
        ));
        for (stop, act, what, label) in moves {
            let selector = format!("ssh-hop-{what}-{number}");
            row = row.child(self.hop_button(stop, act, selector, label.into_owned(), window, cx));
        }
        let problems: Vec<String> = self
            .editor
            .as_ref()
            .filter(|_| !open)
            .map(|editor| {
                let own = editor
                    .problems
                    .iter()
                    .filter(|problem| problem.field.hop().is_some_and(|(of, _)| of == number));
                own.map(|problem| problem_text(*problem)).collect()
            })
            .unwrap_or_default();
        // The open hop says it at its fields.
        let forgets = !open && self.hop_forgets(hop, cx);
        gpui::div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(row)
            .children(forgets.then(|| {
                gpui::div()
                    .debug_selector(move || format!("ssh-hop-forgets-{number}"))
                    .child(page::note(t!("ssh.forgotten_on_save").into_owned()))
            }))
            .children(problems.into_iter().map(|problem| {
                gpui::div()
                    .debug_selector(move || format!("ssh-hop-problem-{number}"))
                    .text_color(gpui::rgb(crate::theme::TEXT))
                    .child(problem)
            }))
    }

    fn hop_button(
        &mut self,
        stop: Stop,
        act: HopAct,
        selector: String,
        label: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        self.button(
            Button {
                stop: Some(stop),
                act: Act::Hop(act),
                selector,
                label,
                tone: Tone::Plain,
            },
            window,
            cx,
        )
    }
}
