//! Any way in may set a further one (`docs/SPEC.md`, "Jeder Zugang
//! berechtigt"): the forms in which a hardware key is the proof, and what
//! the page says of each way.
//!
//! Things are found by the names the page gives them. The tests run in
//! English. No secret in this file is anyone's.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{px, size, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext};
use mimir_proto::{
    KeySends, KeyStatus, SecretText, VaultHealth, VaultLayout, VaultMemory, VaultProof,
    VaultStatus, VaultWay, VaultWayKind,
};
use mimir_ui::page::WIDE_FROM;
use mimir_ui::vault_page::{self, KeptRow, VaultPage, VaultPageEvent, VaultRefusal, VaultView};

type Events = Rc<RefCell<Vec<VaultPageEvent>>>;

const MASTER: &str = "not-a-real-master-password";
const OTHER: &str = "not-the-same-master-password";
const PIN: &str = "not-a-real-pin";
const DESK: &str = "w-key-desk";
const SPARE: &str = "w-key-spare";
const READY: KeyStatus = KeyStatus::Ready {
    tries: 8,
    sends: KeySends::Freely,
};
const WIDE: f32 = WIDE_FROM + 286.;
const TALL: f32 = 2400.;

fn secret(text: &str) -> SecretText {
    SecretText::new(text.to_owned())
}

fn way(id: &str, kind: VaultWayKind, name: &str) -> VaultWay {
    VaultWay {
        id: id.to_owned(),
        kind,
        name: name.to_owned(),
    }
}

fn master_way() -> VaultWay {
    way("w-master", VaultWayKind::MasterPassword, "")
}

fn desk_key() -> VaultWay {
    way(DESK, VaultWayKind::HardwareKey, "Desk key")
}

fn spare_key() -> VaultWay {
    way(SPARE, VaultWayKind::HardwareKey, "Spare key")
}

fn vault(status: VaultStatus, ways: Vec<VaultWay>) -> VaultView {
    VaultView {
        status: Some(status),
        kept: Vec::<KeptRow>::new(),
        directory: Some(PathBuf::from("/home/someone/.local/share/mimir-rs-vault")),
        name: "vault".to_owned(),
        ways,
        key: Some(READY),
        ..VaultView::default()
    }
}

/// A vault of today's format in which nothing is doubtful.
fn health() -> VaultHealth {
    VaultHealth {
        layout: VaultLayout::Current,
        missing: Vec::new(),
        rolled_back: Vec::new(),
        foreign: Vec::new(),
        deleted_while_locked: Vec::new(),
        keys_to_ask: Vec::new(),
        keys_answered: Vec::new(),
        keys_without_pin: Vec::new(),
        keys_pin_changed: Vec::new(),
        keys_pin_claimed: Vec::new(),
        keys_apart: Vec::new(),
        record_orphaned: false,
        ways_changed: false,
        ways_interrupted: false,
        ways_unvouched: false,
        ways_differing: Vec::new(),
        record_set_aside: 0,
        new_key_gives_up: Vec::new(),
    }
}

fn open(
    cx: &mut TestAppContext,
    view: VaultView,
) -> (Entity<VaultPage>, &mut VisualTestContext, Events) {
    cx.update(vault_page::init);
    let (page, cx) =
        cx.add_window_view(|_window, cx| VaultPage::new(view, Some(VaultMemory::PROTECTED), cx));
    let events = Events::default();
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&page, move |_, event: &VaultPageEvent, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
    });
    cx.simulate_resize(size(px(WIDE), px(TALL)));
    (page, cx, events)
}

/// Does what the owner does when the key said how it stands.
fn key_ready(page: &Entity<VaultPage>, cx: &mut VisualTestContext) {
    page.update(cx, |page, cx| {
        let view = VaultView {
            key: Some(READY),
            ..page.view().clone()
        };
        page.set_view(view, cx);
    });
    cx.run_until_parked();
}

fn bounds_if_any(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    // `debug_bounds` wants a name that lives as long as the program.
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(selector)
}

fn shown(cx: &mut VisualTestContext, selector: &str) -> bool {
    bounds_if_any(cx, selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let middle = bounds_if_any(cx, selector)
        .unwrap_or_else(|| panic!("the page shows no {selector}"))
        .center();
    cx.simulate_click(middle, Modifiers::none());
}

fn type_into(cx: &mut VisualTestContext, field: &str, text: &str) {
    click(cx, field);
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input(text);
}

fn problem(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> Option<String> {
    page.read_with(cx, |page, cx| page.problem(cx))
}

fn done(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> Option<String> {
    page.read_with(cx, |page, _| page.done())
}

/// What the page asked its owner for, without its questions to the key.
fn asked(events: &Events) -> Vec<VaultPageEvent> {
    events
        .take()
        .into_iter()
        .filter(|event| *event != VaultPageEvent::KeyStatusRequested)
        .collect()
}

/// From an open vault to the step in which the new key is plugged in.
fn to_the_second_step(page: &Entity<VaultPage>, cx: &mut VisualTestContext) {
    click(cx, "vault-add-key");
    key_ready(page, cx);
    type_into(cx, "vault-proof-pin", PIN);
    click(cx, "vault-prove-key");
    page.update(cx, |page, cx| page.proof_kept(cx));
    key_ready(page, cx);
}

/// Fails if the form of the new key does not offer the master password and
/// every key as the proof, if what was typed for one proof is kept for the
/// other, or if the choice does not change what is sent.
#[gpui::test]
fn the_user_chooses_what_proves(cx: &mut TestAppContext) {
    let ways = vec![master_way(), desk_key(), spare_key()];
    let (page, cx, events) = open(cx, vault(VaultStatus::Unlocked, ways));
    click(cx, "vault-add-key");
    key_ready(&page, cx);
    for choice in [
        "vault-proof-by-master",
        "vault-proof-key-0",
        "vault-proof-key-1",
    ] {
        assert!(shown(cx, choice), "{choice}");
    }
    // The master password, unless the user chooses otherwise: one step.
    assert!(shown(cx, "vault-proof-master") && shown(cx, "vault-add-this-key"));
    type_into(cx, "vault-proof-master", MASTER);

    click(cx, "vault-proof-key-1");
    key_ready(&page, cx);
    assert!(!shown(cx, "vault-proof-master") && !shown(cx, "vault-add-this-key"));
    assert!(shown(cx, "vault-swap-first"));
    let typed = page.read_with(cx, |page, cx| page.typed_all(cx));
    assert_eq!(typed.master, 0);
    // Without the PIN nothing goes out.
    click(cx, "vault-prove-key");
    assert_eq!(asked(&events), []);
    type_into(cx, "vault-proof-pin", PIN);
    click(cx, "vault-prove-key");
    assert_eq!(
        asked(&events),
        [VaultPageEvent::ProveForNewKeyRequested {
            way: SPARE.to_owned(),
            pin: secret(PIN),
            confirmed: false,
        }]
    );
}

/// Fails if the second step does not say what to do now, asks for a proof
/// again, or sends another proof than the one from before.
#[gpui::test]
fn the_second_step_adds_the_key_that_is_plugged_in_instead(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, vault(VaultStatus::Unlocked, vec![desk_key()]));
    to_the_second_step(&page, cx);
    assert!(shown(cx, "vault-form-swap-key") && shown(cx, "vault-swap-now"));
    for part in ["vault-proof-pin", "vault-proof-master", "vault-prove-key"] {
        assert!(!shown(cx, part), "{part}");
    }
    asked(&events);
    type_into(cx, "vault-key-name", "Spare key");
    type_into(cx, "vault-pin", PIN);
    click(cx, "vault-add-this-key");
    assert_eq!(
        asked(&events),
        [VaultPageEvent::AddKeyRequested {
            proof: VaultProof::Before {},
            name: "Spare key".to_owned(),
            pin: secret(PIN),
            confirmed: false,
        }]
    );
    let view = vault(VaultStatus::Unlocked, vec![desk_key(), spare_key()]);
    page.update(cx, |page, cx| page.set_view(view, cx));
    cx.run_until_parked();
    assert!(!shown(cx, "vault-form-swap-key"));
    assert_eq!(done(&page, cx), Some(mimir_ui::text("vault.done_added", "en")));
    // The proof was used: there is nothing to forget.
    assert_eq!(asked(&events), []);
}

/// Fails if a key that was not swapped ends the second step, or if the page
/// does not say to unplug it; and if a proof that is over does not lead back
/// to the first step with its reason.
#[gpui::test]
fn a_key_not_swapped_keeps_the_step_and_a_proof_that_is_over_goes_back(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, vault(VaultStatus::Unlocked, vec![desk_key()]));
    to_the_second_step(&page, cx);
    let send = |cx: &mut VisualTestContext| {
        type_into(cx, "vault-key-name", "Spare key");
        type_into(cx, "vault-pin", PIN);
        click(cx, "vault-add-this-key");
    };
    send(cx);
    page.update(cx, |page, cx| page.refuse(VaultRefusal::KeyAlreadyAWay, cx));
    key_ready(&page, cx);
    assert!(shown(cx, "vault-form-swap-key"));
    let said = problem(&page, cx).expect("the page says why");
    assert!(
        said.contains(&mimir_ui::text("vault.key_not_swapped", "en")),
        "{said}"
    );

    send(cx);
    asked(&events);
    page.update(cx, |page, cx| page.refuse(VaultRefusal::ProofOver, cx));
    key_ready(&page, cx);
    assert!(shown(cx, "vault-form-add-key") && shown(cx, "vault-prove-key"));
    assert!(!shown(cx, "vault-form-swap-key"));
    assert_eq!(
        problem(&page, cx),
        Some(mimir_ui::text("vault.proof_over", "en"))
    );
    assert!(shown(cx, "vault-problem"));
    // The core has none any more: nothing to forget.
    assert_eq!(asked(&events), []);
}

/// Fails if leaving the second step leaves the proof waiting in the core,
/// or if a proof that comes after the form was left is kept.
#[gpui::test]
fn whoever_leaves_the_second_step_has_the_proof_forgotten(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, vault(VaultStatus::Unlocked, vec![desk_key()]));
    to_the_second_step(&page, cx);
    asked(&events);
    click(cx, "vault-cancel");
    assert_eq!(asked(&events), [VaultPageEvent::ProofForgotten]);

    // The first step holds no proof yet.
    click(cx, "vault-add-key");
    key_ready(&page, cx);
    click(cx, "vault-cancel");
    assert_eq!(asked(&events), []);
    page.update(cx, |page, cx| page.proof_kept(cx));
    cx.run_until_parked();
    assert_eq!(asked(&events), [VaultPageEvent::ProofForgotten]);
    assert!(!shown(cx, "vault-form-swap-key"));
}

/// Fails if a vault without a master password offers none, asks for an old
/// one, or sends the new one without the proof of a key; and if one that has
/// a master password does not take a key in the place of the old one.
#[gpui::test]
fn a_master_password_is_set_and_changed_with_a_key(cx: &mut TestAppContext) {
    let (page, cx, events) = open(
        cx,
        vault(VaultStatus::Unlocked, vec![desk_key(), spare_key()]),
    );
    let by_key = || VaultPageEvent::SetMasterByKeyRequested {
        way: DESK.to_owned(),
        pin: secret(PIN),
        confirmed: false,
        new: secret(OTHER),
    };
    click(cx, "vault-set-master");
    key_ready(&page, cx);
    assert!(shown(cx, "vault-form-change") && !shown(cx, "vault-old"));
    type_into(cx, "vault-proof-pin", PIN);
    type_into(cx, "vault-new", OTHER);
    // Typed once is not enough.
    click(cx, "vault-change");
    assert_eq!(asked(&events), []);
    type_into(cx, "vault-new-again", OTHER);
    click(cx, "vault-change");
    assert_eq!(asked(&events), [by_key()]);

    let ways = vec![desk_key(), spare_key(), master_way()];
    let view = vault(VaultStatus::Unlocked, ways);
    page.update(cx, |page, cx| page.set_view(view, cx));
    cx.run_until_parked();
    assert_eq!(
        done(&page, cx),
        Some(mimir_ui::text("vault.done_master_set", "en"))
    );
    assert!(!shown(cx, "vault-set-master"));

    // Now there is one: the old password proves, or a key instead of it.
    click(cx, "vault-change-password");
    assert!(shown(cx, "vault-old") && shown(cx, "vault-proof-by-master"));
    click(cx, "vault-proof-key-0");
    key_ready(&page, cx);
    assert!(!shown(cx, "vault-old"));
    type_into(cx, "vault-proof-pin", PIN);
    type_into(cx, "vault-new", OTHER);
    type_into(cx, "vault-new-again", OTHER);
    click(cx, "vault-change");
    assert_eq!(asked(&events), [by_key()]);
}

/// What the page says under the row of this way.
fn says(page: &Entity<VaultPage>, cx: &mut VisualTestContext, way: &VaultWay) -> Vec<String> {
    page.read_with(cx, |page, _| page.way_says(way))
}

fn texts(keys: &[&str]) -> Vec<String> {
    keys.iter().map(|key| mimir_ui::text(key, "en")).collect()
}

/// Fails if a row says something else than how its way stands, what it can
/// do as things are, and what to do first where it cannot be removed.
#[gpui::test]
fn each_row_says_what_its_way_can_do(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, vault(VaultStatus::Unlocked, vec![master_way()]));
    let mut stands = |status, ways: &[VaultWay], health: VaultHealth, way: &VaultWay| {
        let view = vault(status, ways.to_vec());
        page.update(cx, |page, cx| {
            page.set_view(view, cx);
            page.set_health(health, cx);
        });
        cx.run_until_parked();
        assert!(shown(cx, "vault-way-says-0"));
        says(&page, cx, way)
    };
    let (master, desk, spare) = (master_way(), desk_key(), spare_key());
    let open = VaultStatus::Unlocked;
    let locked = VaultStatus::Locked;

    // Locked: what opens it.
    let both = [master.clone(), desk.clone()];
    assert_eq!(
        stands(locked, &both, health(), &master),
        texts(&["vault.way_opens_master"])
    );
    assert_eq!(
        stands(locked, &both, health(), &desk),
        texts(&["vault.way_pin_bound", "vault.way_opens_key"])
    );

    // Open, one key beside the master password, which has to stay.
    assert_eq!(
        stands(open, &both, health(), &master),
        texts(&["vault.way_can_master", "vault.way_stays_master"])
    );
    assert_eq!(
        stands(open, &both, health(), &desk),
        texts(&["vault.way_pin_bound", "vault.way_can_key"])
    );

    // The last way in is a key: what to do before it can go.
    assert_eq!(
        stands(open, std::slice::from_ref(&desk), health(), &desk),
        texts(&[
            "vault.way_pin_bound",
            "vault.way_can_key_alone",
            "vault.way_stays_key"
        ])
    );

    // Two keys: one known apart with a PIN that is only claimed, one not
    // known apart whose PIN is not bound.
    let two = [master.clone(), desk.clone(), spare.clone()];
    let mixed = || VaultHealth {
        keys_apart: vec![DESK.to_owned()],
        keys_pin_claimed: vec![desk_key()],
        keys_without_pin: vec![spare_key()],
        ..health()
    };
    assert_eq!(
        stands(open, &two, mixed(), &desk),
        texts(&[
            "vault.way_pin_claimed",
            "vault.way_apart",
            "vault.way_can_key"
        ])
    );
    assert_eq!(
        stands(open, &two, mixed(), &spare),
        texts(&[
            "vault.way_pin_not_bound",
            "vault.way_not_apart",
            "vault.way_can_key"
        ])
    );

    // The file was changed at this key: it opens nothing, so the row
    // promises nothing.
    let changed = VaultHealth {
        keys_pin_changed: vec![desk_key()],
        ..health()
    };
    assert_eq!(
        stands(open, &two, changed, &desk),
        texts(&["vault.way_pin_changed"])
    );
}
