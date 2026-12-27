//! What the page "Vault" recommends under the ways in (`docs/SPEC.md`,
//! "Empfehlung unter der Liste der Zugänge"): a first or a second hardware
//! key, and with two of them why it does not recommend to remove the master
//! password (decision 20 of 25 December 2026).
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
use mimir_ui::vault_page::{self, KeptRow, VaultPage, VaultPageEvent, VaultView};

type Events = Rc<RefCell<Vec<VaultPageEvent>>>;

const MASTER: &str = "not-a-real-master-password";
const MASTER_WAY: &str = "w-master";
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

fn master_way() -> VaultWay {
    VaultWay {
        id: MASTER_WAY.to_owned(),
        kind: VaultWayKind::MasterPassword,
        name: String::new(),
    }
}

fn key_way(id: &str, name: &str) -> VaultWay {
    VaultWay {
        id: id.to_owned(),
        kind: VaultWayKind::HardwareKey,
        name: name.to_owned(),
    }
}

fn desk_key() -> VaultWay {
    key_way(DESK, "Desk key")
}

fn spare_key() -> VaultWay {
    key_way(SPARE, "Spare key")
}

/// An open vault with these ways, and a key that is plugged in and takes
/// a PIN.
fn open_with(ways: Vec<VaultWay>) -> VaultView {
    VaultView {
        status: Some(VaultStatus::Unlocked),
        kept: Vec::<KeptRow>::new(),
        directory: Some(PathBuf::from("/home/someone/.local/share/mimir-rs-vault")),
        name: "vault".to_owned(),
        ways,
        key: Some(READY),
        ..VaultView::default()
    }
}

/// How the vault stands: its format, the keys still to answer for a new
/// key, and those that have.
fn health(layout: VaultLayout, to_ask: Vec<VaultWay>, answered: &[&str]) -> VaultHealth {
    VaultHealth {
        layout,
        missing: Vec::new(),
        rolled_back: Vec::new(),
        foreign: Vec::new(),
        deleted_while_locked: Vec::new(),
        keys_to_ask: to_ask,
        keys_answered: answered.iter().map(|id| (*id).to_owned()).collect(),
        keys_without_pin: Vec::new(),
        keys_pin_changed: Vec::new(),
        keys_pin_claimed: Vec::new(),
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

/// Does what the owner does when it knows how the vault stands.
fn set_health(page: &Entity<VaultPage>, cx: &mut VisualTestContext, health: VaultHealth) {
    page.update(cx, |page, cx| page.set_health(health, cx));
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

/// The two recommendations, and why there is no third.
const ADVICE: [&str; 3] = [
    "vault-advice-first-key",
    "vault-advice-second-key",
    "vault-advice-master-stays",
];

fn all_three() -> Vec<VaultWay> {
    vec![master_way(), desk_key(), spare_key()]
}

/// Holds that the page says this and nothing else, and that no advice leads
/// to the removal of the master password.
fn assert_advice(cx: &mut VisualTestContext, name: &str, expected: Option<&str>) {
    for part in ADVICE {
        assert_eq!(shown(cx, part), expected == Some(part), "{name}: {part}");
    }
    for part in ["vault-advice-remove-master", "vault-advice-remove"] {
        assert!(!shown(cx, part), "{name}: {part}");
    }
}

/// Two entries can be one device that was added twice, and Mimir cannot tell.
/// The page recommended the removal of the master password then: who followed
/// it and lost the device lost every secret (decision 20 of 25 December
/// 2026, turned round until the same key is refused a second time).
///
/// Fails if the removal is recommended again, or if the page does not say
/// why it is not. The row still removes it, with its warning and its proof.
#[gpui::test]
fn with_two_keys_the_page_says_why_the_master_password_stays(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, open_with(all_three()));
    set_health(
        &page,
        cx,
        health(VaultLayout::Current, Vec::new(), &[DESK, SPARE]),
    );
    assert_advice(cx, "two keys", Some("vault-advice-master-stays"));
    // It stands under the list.
    let place = |cx: &mut VisualTestContext, part: &str| {
        bounds_if_any(cx, part).unwrap_or_else(|| panic!("the page shows no {part}"))
    };
    let list = place(cx, "vault-way-2");
    assert!(list.bottom() <= place(cx, "vault-advice-master-stays").top());

    // One step into the form from the row. Nothing is sent.
    click(cx, "vault-way-remove-0");
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    assert!(shown(cx, "vault-form-remove") && shown(cx, "vault-proof-master"));
    // What it means is read before the proof is typed.
    let lost = place(cx, "vault-remove-key-lost");
    assert!(lost.bottom() <= place(cx, "vault-proof-master").top());
    // While the form is open nothing is recommended beside it.
    assert_advice(cx, "the form is open", None);

    // Without the proof nothing goes; with it, the master password.
    click(cx, "vault-remove-yes");
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    type_into(cx, "vault-proof-master", MASTER);
    click(cx, "vault-remove-yes");
    assert_eq!(
        *events.borrow(),
        [VaultPageEvent::RemoveWayRequested {
            proof: VaultProof::Master {
                master: secret(MASTER),
            },
            way: MASTER_WAY.to_owned(),
        }]
    );

    // The master password is gone: there is nothing left to recommend.
    let view = open_with(vec![desk_key(), spare_key()]);
    page.update(cx, |page, cx| page.set_view(view, cx));
    assert!(!shown(cx, "vault-form-remove"));
    assert_advice(cx, "removed", None);
}

/// Fails if one key is taken for enough to go without the master password,
/// or if the second key is not recommended where one can be added.
#[gpui::test]
fn with_one_key_the_page_recommends_a_second_and_keeps_the_master_password(
    cx: &mut TestAppContext,
) {
    let (_page, cx, _events) = open(cx, open_with(vec![master_way(), desk_key()]));
    assert_advice(cx, "one key", Some("vault-advice-second-key"));
    // The master password has no action that removes it, here or in its row.
    assert!(!shown(cx, "vault-way-remove-0"));
    // The action that adds a key stands right above and opens its form.
    click(cx, "vault-add-key");
    assert!(shown(cx, "vault-form-add-key"));
    assert_advice(cx, "the form is open", None);
}

/// Fails if the page recommends something that cannot be done as the vault
/// stands, would lock the user out of this run, or is done already.
#[gpui::test]
fn the_page_recommends_nothing_that_is_done_or_cannot_be_done(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, VaultView::default());
    let first = Some("vault-advice-first-key");
    let second = Some("vault-advice-second-key");
    let stays = Some("vault-advice-master-stays");
    let locked = |ways: Vec<VaultWay>| VaultView {
        status: Some(VaultStatus::Locked),
        ..open_with(ways)
    };
    let no_keys_here = |ways: Vec<VaultWay>| VaultView {
        key: Some(KeyStatus::Unavailable),
        ..open_with(ways)
    };
    let cases: Vec<(&str, VaultView, Option<&str>)> = vec![
        ("no key", open_with(vec![master_way()]), first),
        ("one key", open_with(vec![master_way(), desk_key()]), second),
        ("two keys", open_with(all_three()), stays),
        // The master password is no way in any more.
        (
            "two keys alone",
            open_with(vec![desk_key(), spare_key()]),
            None,
        ),
        // A locked vault takes and loses no way.
        ("locked, no key", locked(vec![master_way()]), None),
        (
            "locked, one key",
            locked(vec![master_way(), desk_key()]),
            None,
        ),
        ("locked, two keys", locked(all_three()), None),
        // Without the master password this run could not open the vault.
        (
            "no hardware keys in this run",
            no_keys_here(all_three()),
            None,
        ),
        (
            "none can be added in this run",
            no_keys_here(vec![master_way(), desk_key()]),
            None,
        ),
        // The core has not named the ways.
        ("ways not known", open_with(Vec::new()), None),
    ];
    for (name, view, expected) in cases {
        for view in [VaultView::default(), view] {
            page.update(cx, |page, cx| page.set_view(view, cx));
        }
        assert_advice(cx, name, expected);
    }
}

/// Fails if the removal is recommended for a vault of the older format,
/// which would get no new key by it.
#[gpui::test]
fn an_older_vault_is_taken_over_before_its_master_password_is_spoken_of(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, open_with(all_three()));
    set_health(
        &page,
        cx,
        health(VaultLayout::Old, vec![desk_key(), spare_key()], &[]),
    );
    assert!(shown(cx, "vault-takeover"));
    assert_advice(cx, "an older format", None);
}

/// Fails if the form does not say that keys still have to answer, or offers
/// a way past them.
#[gpui::test]
fn keys_that_still_have_to_answer_are_said_in_the_form(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, open_with(all_three()));
    set_health(
        &page,
        cx,
        health(VaultLayout::Current, vec![spare_key()], &[DESK]),
    );
    assert_advice(cx, "a key is missing", Some("vault-advice-master-stays"));
    click(cx, "vault-way-remove-0");
    assert!(shown(cx, "vault-form-remove") && shown(cx, "vault-keys-waiting"));
    assert!(!shown(cx, "vault-remove-yes"));
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
}

/// Fails if the warning is tied to the recommendation instead of to the
/// removal of the master password, or shown for the removal of a key.
#[gpui::test]
fn the_warning_stands_in_the_form_whichever_action_opened_it(cx: &mut TestAppContext) {
    let (_page, cx, _events) = open(cx, open_with(all_three()));
    click(cx, "vault-way-remove-0");
    assert!(shown(cx, "vault-form-remove") && shown(cx, "vault-remove-key-lost"));
    click(cx, "vault-remove-no");
    click(cx, "vault-way-remove-1");
    assert!(shown(cx, "vault-form-remove"));
    assert!(!shown(cx, "vault-remove-key-lost"));
}

/// Fails if a text loses what the owner wants said before the step.
#[test]
fn the_warning_says_what_is_lost_and_that_the_keys_belong_in_different_places() {
    let german = mimir_ui::text("vault.key_lost", "de");
    for part in [
        "Key weg = Daten weg",
        "verschiedene Geräte",
        "an verschiedenen Orten",
        "erkennt nicht",
    ] {
        assert!(german.contains(part), "{part}: {german}");
    }
    let english = mimir_ui::text("vault.key_lost", "en");
    for part in [
        "Key lost = data lost",
        "different devices",
        "in different places",
        "cannot tell",
    ] {
        assert!(english.contains(part), "{part}: {english}");
    }
    // Each is a recommendation in its words, and the third says why it is
    // none.
    let why = mimir_ui::text("vault.advice_master_stays_why", "de");
    assert!(why.contains("Einträge, nicht Geräte"), "{why}");
    let why = mimir_ui::text("vault.advice_master_stays_why", "en");
    assert!(why.contains("entries, not devices"), "{why}");
    for key in ["vault.advice_first_key", "vault.advice_second_key"] {
        assert!(
            mimir_ui::text(key, "de").starts_with("Empfohlen: "),
            "{key}"
        );
        assert!(
            mimir_ui::text(key, "en").starts_with("Recommended: "),
            "{key}"
        );
    }
}
