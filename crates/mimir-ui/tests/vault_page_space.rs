//! The room between the buttons of the page "Vault" (`docs/SPEC.md`,
//! "Seiten statt Dialoge"; `docs/UI-SEITEN.md`, "Maße"): the same as on
//! every other page, side by side and one above the other, in the page
//! itself and in its forms.
//!
//! Things are found by the names the page gives them. The tests run in
//! English. No secret in this file is anyone's.

use gpui::{px, size, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext};
use mimir_proto::{
    KeySends, KeyStatus, SecretSlot, VaultAutoLock, VaultHealth, VaultLayout, VaultLocking,
    VaultMemory, VaultStatus, VaultWay, VaultWayKind,
};
use mimir_ui::page::WIDE_FROM;
use mimir_ui::theme::CONTROL_GAP;
use mimir_ui::vault_page::{self, KeptRow, VaultPage, VaultView};

const READY: KeyStatus = KeyStatus::Ready {
    tries: 8,
    sends: KeySends::Freely,
};
/// A window with the rail, and one the owner looks at the pages in.
const WIDTHS: [f32; 2] = [WIDE_FROM + 286., 640.];
/// Tall enough for the longest form with everything under it.
const TALL: f32 = 8000.;
/// Half a pixel for rounding.
const SLACK: f32 = 0.5;

fn way(id: &str, kind: VaultWayKind, name: &str) -> VaultWay {
    VaultWay {
        id: id.to_owned(),
        kind,
        name: name.to_owned(),
    }
}

fn keys() -> Vec<VaultWay> {
    vec![
        way("w-key-desk", VaultWayKind::HardwareKey, "Desk key"),
        way("w-key-spare", VaultWayKind::HardwareKey, "Spare key"),
    ]
}

/// An open vault with a master password, two hardware keys that still have
/// to answer for a new key, and one secret of a profile.
fn open(
    cx: &mut TestAppContext,
    layout: VaultLayout,
) -> (Entity<VaultPage>, &mut VisualTestContext) {
    let mut ways = vec![way("w-master", VaultWayKind::MasterPassword, "")];
    ways.extend(keys());
    let view = VaultView {
        status: Some(VaultStatus::Unlocked),
        kept: vec![KeptRow {
            profile: "p-build".to_owned(),
            name: Some("Build server".to_owned()),
            slot: SecretSlot::Login,
            hop: None,
        }],
        directory: Some("/home/someone/.local/share/mimir-rs-vault".into()),
        name: "vault".to_owned(),
        ways,
        key: Some(READY),
        ..VaultView::default()
    };
    let health = VaultHealth {
        layout,
        missing: Vec::new(),
        rolled_back: Vec::new(),
        foreign: Vec::new(),
        deleted_while_locked: Vec::new(),
        keys_to_ask: keys(),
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
    };
    let locking = VaultLocking {
        auto_lock: VaultAutoLock::After30Minutes,
        locks_in_seconds: Some(1800),
        failed_attempts: 0,
        password_wait_seconds: 0,
        password_closed: false,
        suspend_watched: true,
        screen_lock_watched: false,
        screen_saver_watched: false,
        screen_lock_heard: false,
        held_instead: None,
        screen_lock_not_asked: false,
        memory: VaultMemory::PROTECTED,
    };
    cx.update(vault_page::init);
    let (page, cx) =
        cx.add_window_view(|_window, cx| VaultPage::new(view, Some(VaultMemory::PROTECTED), cx));
    page.update(cx, |page, cx| {
        page.set_health(health, cx);
        page.set_locking(locking, cx);
    });
    cx.run_until_parked();
    (page, cx)
}

fn resize(cx: &mut VisualTestContext, width: f32) {
    cx.simulate_resize(size(px(width), px(TALL)));
    cx.run_until_parked();
}

/// Does what the owner does when the key said how it stands: a form asks
/// for it as it opens.
fn key_is_ready(page: &Entity<VaultPage>, cx: &mut VisualTestContext) {
    page.update(cx, |page, cx| {
        let view = VaultView {
            key: Some(READY),
            ..page.view().clone()
        };
        page.set_view(view, cx);
    });
    cx.run_until_parked();
}

fn bounds(cx: &mut VisualTestContext, name: &str) -> Bounds<Pixels> {
    // `debug_bounds` wants a name that lives as long as the program.
    let name: &'static str = Box::leak(name.to_owned().into_boxed_str());
    cx.debug_bounds(name)
        .unwrap_or_else(|| panic!("the page shows no {name}"))
}

fn click(cx: &mut VisualTestContext, name: &str) {
    let middle = bounds(cx, name).center();
    cx.simulate_click(middle, Modifiers::none());
    cx.run_until_parked();
}

/// Every two of these are [`CONTROL_GAP`] apart, beside or above each
/// other.
fn stand_apart(cx: &mut VisualTestContext, names: &[&str], at: &str) {
    let places: Vec<_> = names.iter().map(|name| (*name, bounds(cx, name))).collect();
    for (index, (one, a)) in places.iter().enumerate() {
        for (other, b) in &places[index + 1..] {
            let beside = (b.left() - a.right()).max(a.left() - b.right());
            let above = (b.top() - a.bottom()).max(a.top() - b.bottom());
            let gap = f32::from(beside.max(above));
            assert!(
                gap >= CONTROL_GAP - SLACK,
                "{at}: {one} and {other} are {gap} apart: {a:?}, {b:?}"
            );
        }
    }
}

/// The actions that ask the two keys for their answers.
const ASKED: [&str; 2] = ["vault-new-key-ask-0", "vault-new-key-ask-1"];
/// The choices of when the vault locks by itself.
const CHOICES: [&str; 5] = [
    "vault-auto-lock-after_5_minutes",
    "vault-auto-lock-after_15_minutes",
    "vault-auto-lock-after_30_minutes",
    "vault-auto-lock-after_60_minutes",
    "vault-auto-lock-only_screen_lock_and_suspend",
];

/// What was seen on 31 December 2026: "Add a hardware key" and "Keep only
/// what is here" 4 pixels apart, and the choices of the lock as well. Fails
/// if a row of the page sets a gap below that of the other pages, or if two
/// rows of buttons that follow each other stand closer.
#[gpui::test]
fn the_buttons_of_the_page_stand_apart(cx: &mut TestAppContext) {
    let (_page, cx) = open(cx, VaultLayout::Current);
    for width in WIDTHS {
        resize(cx, width);
        let at = format!("{width} px");
        stand_apart(cx, &CHOICES, &at);
        stand_apart(cx, &ASKED, &at);
        stand_apart(cx, &["vault-add-key", "vault-keep-only"], &at);
        stand_apart(cx, &["vault-export", "vault-import"], &at);
        click(cx, "vault-delete-0");
        stand_apart(cx, &["vault-delete-yes-0", "vault-delete-no-0"], &at);
        click(cx, "vault-delete-no-0");
    }
}

/// The same in the forms: the choice of the proof, the keys that are asked,
/// and the two buttons a form ends with ("Add this key" and "Cancel" stood
/// 4 pixels apart).
#[gpui::test]
fn the_buttons_of_the_forms_stand_apart(cx: &mut TestAppContext) {
    let proofs = [
        "vault-proof-by-master",
        "vault-proof-key-0",
        "vault-proof-key-1",
    ];
    let (page, cx) = open(cx, VaultLayout::Current);
    for width in WIDTHS {
        resize(cx, width);
        let at = format!("{width} px");
        click(cx, "vault-add-key");
        key_is_ready(&page, cx);
        stand_apart(cx, &proofs, &at);
        stand_apart(cx, &["vault-add-this-key", "vault-cancel"], &at);
        click(cx, "vault-cancel");
        click(cx, "vault-keep-only");
        key_is_ready(&page, cx);
        stand_apart(cx, &proofs, &at);
        stand_apart(cx, &ASKED, &at);
        click(cx, "vault-cancel");
    }
}

/// And in the form that takes an older vault over, where two keys answer
/// first.
#[gpui::test]
fn the_buttons_of_the_takeover_stand_apart(cx: &mut TestAppContext) {
    let (page, cx) = open(cx, VaultLayout::Old);
    for width in WIDTHS {
        resize(cx, width);
        click(cx, "vault-take-over");
        key_is_ready(&page, cx);
        stand_apart(cx, &ASKED, &format!("{width} px"));
        click(cx, "vault-take-over-no");
    }
}
