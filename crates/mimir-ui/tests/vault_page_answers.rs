//! The hardware keys answer in the form that needs them (`docs/SPEC.md`,
//! "Die Schlüssel antworten im Formular"), and no form of the page "Vault"
//! ends with nothing but the action that leaves it.
//!
//! The owner found it on 31 December 2026: a vault of the older format with
//! a master password and one hardware key. The form of the takeover took the
//! master password, said that the key had still to answer, and offered "Not
//! now" and nothing else.
//!
//! The tests run in English. No secret in this file is anyone's.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{px, size, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext};
use mimir_proto::{
    KeyRefusal, KeySends, KeyStatus, SecretSlot, SecretText, VaultHealth, VaultLayout, VaultMemory,
    VaultProof, VaultStatus, VaultWay, VaultWayKind,
};
use mimir_ui::page::WIDE_FROM;
use mimir_ui::vault_page::{self, KeptRow, VaultPage, VaultPageEvent, VaultRefusal, VaultView};

type Events = Rc<RefCell<Vec<VaultPageEvent>>>;

const MASTER: &str = "not-a-real-master-password";
const OTHER: &str = "not-the-same-as-the-first";
const PIN: &str = "not-a-real-pin";
const MASTER_WAY: &str = "w-master";
const DESK: &str = "w-key-desk";
const SPARE: &str = "w-key-spare";
const THIRD: &str = "w-key-third";
const READY: KeyStatus = KeyStatus::Ready {
    tries: 8,
    sends: KeySends::Freely,
};
const WIDE: f32 = WIDE_FROM + 286.;
/// Tall enough for the longest form with everything under it.
const TALL: f32 = 6000.;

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
    way(MASTER_WAY, VaultWayKind::MasterPassword, "")
}

fn desk_key() -> VaultWay {
    way(DESK, VaultWayKind::HardwareKey, "Desk key")
}

fn spare_key() -> VaultWay {
    way(SPARE, VaultWayKind::HardwareKey, "Spare key")
}

fn third_key() -> VaultWay {
    way(THIRD, VaultWayKind::HardwareKey, "Third key")
}

/// A vault with one secret of a profile, and a key that takes a PIN.
fn vault(status: VaultStatus, ways: Vec<VaultWay>) -> VaultView {
    VaultView {
        status: Some(status),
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
    }
}

/// How the vault stands: its format, the keys still to answer for a new
/// key, those that have, and those known to be different devices.
fn health(
    layout: VaultLayout,
    to_ask: Vec<VaultWay>,
    answered: &[&str],
    apart: &[&str],
) -> VaultHealth {
    let ids = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect();
    VaultHealth {
        layout,
        missing: Vec::new(),
        rolled_back: Vec::new(),
        foreign: Vec::new(),
        deleted_while_locked: Vec::new(),
        keys_to_ask: to_ask,
        keys_answered: ids(answered),
        keys_without_pin: Vec::new(),
        keys_pin_changed: Vec::new(),
        keys_pin_claimed: Vec::new(),
        keys_apart: ids(apart),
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

fn set_health(page: &Entity<VaultPage>, cx: &mut VisualTestContext, health: VaultHealth) {
    page.update(cx, |page, cx| page.set_health(health, cx));
    cx.run_until_parked();
}

/// Does what the owner does when the core answered a key's answer.
fn answered(page: &Entity<VaultPage>, cx: &mut VisualTestContext, health: VaultHealth) {
    page.update(cx, |page, cx| page.answered(health, cx));
    cx.run_until_parked();
}

/// Does what the owner does when the core has said what the key says.
fn key_says(page: &Entity<VaultPage>, cx: &mut VisualTestContext, key: Option<KeyStatus>) {
    page.update(cx, |page, cx| {
        let view = VaultView {
            key,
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
    cx.run_until_parked();
}

fn type_into(cx: &mut VisualTestContext, field: &str, text: &str) {
    click(cx, field);
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input(text);
}

/// How many characters all fields hold together.
fn typed(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> usize {
    page.read_with(cx, |page, cx| {
        let typed = page.typed_all(cx);
        typed.master + typed.again + typed.new + typed.name + typed.pin + typed.proof_pin
    })
}

fn last(events: &Events) -> Option<VaultPageEvent> {
    events.borrow().last().cloned()
}

/// From within a form: the action of the first key that waits, its PIN once
/// it has said how it stands, and the touch. The core has not answered yet.
fn send_the_first_key(
    page: &Entity<VaultPage>,
    cx: &mut VisualTestContext,
    events: &Events,
    way: &str,
) {
    click(cx, "vault-new-key-ask-0");
    assert!(shown(cx, "vault-form-new-key-answer"));
    // No field for a PIN before the key has said how many tries are left.
    assert_eq!(last(events), Some(VaultPageEvent::KeyStatusRequested));
    assert!(!shown(cx, "vault-pin"));
    key_says(page, cx, Some(READY));
    assert!(shown(cx, "vault-tries"));
    type_into(cx, "vault-pin", PIN);
    click(cx, "vault-new-key-answer");
    assert_eq!(
        last(events),
        Some(VaultPageEvent::NewKeyAnswerRequested {
            way: way.to_owned(),
            pin: secret(PIN),
            confirmed: false,
        })
    );
    assert_eq!(typed(page, cx), 0, "the PIN is kept nowhere");
}

/// Holds that the form waits for keys: it offers the first one's action and
/// shows no field and no action that sends it.
fn assert_asks_for_a_key(cx: &mut VisualTestContext, form: &str, send: &str) {
    assert!(shown(cx, form), "{form}");
    assert!(shown(cx, "vault-keys-waiting"), "{form}");
    assert!(shown(cx, "vault-new-key-ask-0"), "{form}");
    assert!(!shown(cx, send), "{form}: {send}");
    for field in [
        "vault-proof-master",
        "vault-proof-pin",
        "vault-old",
        "vault-new",
        "vault-new-again",
        "vault-pin",
    ] {
        assert!(!shown(cx, field), "{form}: {field}");
    }
}

/// The owner's case. Fails if the form of the takeover does not offer the
/// action of the key, if it shows the field of the master password before
/// the key has answered, or if the answer leads to the page instead of back
/// to the form.
#[gpui::test]
fn a_key_answers_in_the_form_of_the_takeover_and_leads_back_to_it(cx: &mut TestAppContext) {
    let ways = vec![master_way(), way(DESK, VaultWayKind::HardwareKey, "FIDO")];
    let fido = ways[1].clone();
    let (page, cx, events) = open(cx, vault(VaultStatus::Unlocked, ways));
    let waits = health(VaultLayout::Old, vec![fido], &[], &[]);
    set_health(&page, cx, waits);

    click(cx, "vault-take-over");
    assert_asks_for_a_key(cx, "vault-form-take-over", "vault-take-over-yes");
    assert!(shown(cx, "vault-takeover-does") && shown(cx, "vault-take-over-no"));

    send_the_first_key(&page, cx, &events, DESK);
    answered(
        &page,
        cx,
        health(VaultLayout::Old, Vec::new(), &[DESK], &[]),
    );

    // The same form, now with its field and the action that confirms.
    assert!(shown(cx, "vault-form-take-over"));
    assert!(!shown(cx, "vault-keys-waiting") && !shown(cx, "vault-form-new-key-answer"));
    assert!(shown(cx, "vault-done"), "the page says that the key answered");
    type_into(cx, "vault-proof-master", MASTER);
    click(cx, "vault-take-over-yes");
    assert_eq!(
        last(&events),
        Some(VaultPageEvent::TakeOverRequested {
            proof: VaultProof::Master {
                master: secret(MASTER),
            },
        })
    );
}

/// Fails if a second key is not offered after the first, or if the form that
/// changes the master password is not there again after each.
#[gpui::test]
fn two_keys_answer_one_after_the_other_before_a_new_master_password(cx: &mut TestAppContext) {
    let ways = vec![master_way(), desk_key(), spare_key()];
    let (page, cx, events) = open(cx, vault(VaultStatus::Unlocked, ways));
    let current = VaultLayout::Current;
    let both = health(current, vec![desk_key(), spare_key()], &[], &[]);
    set_health(&page, cx, both);

    click(cx, "vault-change-password");
    assert_asks_for_a_key(cx, "vault-form-change", "vault-change");
    assert!(shown(cx, "vault-new-key-ask-1"));

    send_the_first_key(&page, cx, &events, DESK);
    answered(
        &page,
        cx,
        health(current, vec![spare_key()], &[DESK], &[]),
    );
    assert_asks_for_a_key(cx, "vault-form-change", "vault-change");
    assert!(!shown(cx, "vault-new-key-ask-1"));

    send_the_first_key(&page, cx, &events, SPARE);
    answered(
        &page,
        cx,
        health(current, Vec::new(), &[DESK, SPARE], &[]),
    );
    assert!(shown(cx, "vault-form-change") && !shown(cx, "vault-keys-waiting"));
    type_into(cx, "vault-old", MASTER);
    type_into(cx, "vault-new", OTHER);
    type_into(cx, "vault-new-again", OTHER);
    click(cx, "vault-change");
    assert_eq!(
        last(&events),
        Some(VaultPageEvent::ChangePasswordRequested {
            old: secret(MASTER),
            new: secret(OTHER),
        })
    );
}

/// Fails if the form asks the key that goes, or loses which way it was
/// about while the one that stays answers.
#[gpui::test]
fn the_key_that_stays_answers_in_the_form_that_removes_the_other(cx: &mut TestAppContext) {
    let ways = vec![master_way(), desk_key(), spare_key()];
    let (page, cx, events) = open(cx, vault(VaultStatus::Unlocked, ways));
    let current = VaultLayout::Current;
    let both = health(current, vec![desk_key(), spare_key()], &[], &[]);
    set_health(&page, cx, both);

    click(cx, "vault-way-remove-2");
    assert_asks_for_a_key(cx, "vault-form-remove", "vault-remove-yes");
    assert!(shown(cx, "vault-form-way") && !shown(cx, "vault-new-key-ask-1"));

    send_the_first_key(&page, cx, &events, DESK);
    answered(
        &page,
        cx,
        health(current, vec![spare_key()], &[DESK], &[]),
    );
    assert!(shown(cx, "vault-form-remove") && !shown(cx, "vault-keys-waiting"));
    type_into(cx, "vault-proof-master", MASTER);
    click(cx, "vault-remove-yes");
    assert_eq!(
        last(&events),
        Some(VaultPageEvent::RemoveWayRequested {
            proof: VaultProof::Master {
                master: secret(MASTER),
            },
            way: SPARE.to_owned(),
        })
    );
}

/// Fails if leaving the question to a key leaves the form as well, if
/// something typed stays, if a refusal of the key leads away from it, or if
/// the form cannot be left.
#[gpui::test]
fn leaving_the_question_to_a_key_leads_back_and_sends_nothing(cx: &mut TestAppContext) {
    let ways = vec![master_way(), desk_key()];
    let (page, cx, events) = open(cx, vault(VaultStatus::Unlocked, ways));
    set_health(
        &page,
        cx,
        health(VaultLayout::Old, vec![desk_key()], &[], &[]),
    );
    click(cx, "vault-take-over");
    for by_key in [false, true] {
        click(cx, "vault-new-key-ask-0");
        key_says(&page, cx, Some(READY));
        type_into(cx, "vault-pin", PIN);
        if by_key {
            cx.simulate_keystrokes("escape");
            cx.run_until_parked();
        } else {
            click(cx, "vault-cancel");
        }
        assert_eq!(typed(&page, cx), 0);
        assert_asks_for_a_key(cx, "vault-form-take-over", "vault-take-over-yes");
    }
    let asked = |event: &VaultPageEvent| *event != VaultPageEvent::KeyStatusRequested;
    assert!(!events.borrow().iter().any(asked), "{:?}", events.borrow());

    // A wrong PIN: the question stays, with what the key said.
    send_the_first_key(&page, cx, &events, DESK);
    let wrong = VaultRefusal::KeyRefused {
        why: KeyRefusal::WrongPin,
        tries: Some(7),
    };
    page.update(cx, |page, cx| page.refuse(wrong, cx));
    key_says(&page, cx, Some(READY));
    assert!(shown(cx, "vault-form-new-key-answer") && shown(cx, "vault-problem"));
    click(cx, "vault-cancel");
    assert!(shown(cx, "vault-form-take-over") && !shown(cx, "vault-problem"));

    // Out of the form: the section of the page offers the same action, and
    // from there the answer leads to the page.
    click(cx, "vault-take-over-no");
    assert!(!shown(cx, "vault-form-take-over") && shown(cx, "vault-new-key"));
    send_the_first_key(&page, cx, &events, DESK);
    answered(
        &page,
        cx,
        health(VaultLayout::Old, Vec::new(), &[DESK], &[]),
    );
    assert!(!shown(cx, "vault-form-take-over") && !shown(cx, "vault-form-new-key-answer"));
    assert!(shown(cx, &format!("vault-new-key-answered-{DESK}")));
}

/// Fails if a field that is not shown any more keeps what was typed in it,
/// or if a vault that locks leaves any of the two forms open.
#[gpui::test]
fn nothing_typed_stays_behind_a_form_that_waits_for_a_key(cx: &mut TestAppContext) {
    let ways = || vec![master_way(), desk_key(), spare_key()];
    let current = VaultLayout::Current;
    let apart = [DESK, SPARE];
    let ready = || health(current, Vec::new(), &apart, &apart);
    let (page, cx, _events) = open(cx, vault(VaultStatus::Unlocked, ways()));
    for later in [
        health(current, vec![desk_key()], &[SPARE], &apart),
        // Not a key that waits: the keys are not known apart any more.
        health(current, Vec::new(), &apart, &[]),
    ] {
        set_health(&page, cx, ready());
        click(cx, "vault-way-remove-0");
        type_into(cx, "vault-proof-master", MASTER);
        assert_eq!(typed(&page, cx), MASTER.len());
        set_health(&page, cx, later);
        assert!(shown(cx, "vault-form-remove"));
        assert!(!shown(cx, "vault-proof-master") && !shown(cx, "vault-remove-yes"));
        assert_eq!(typed(&page, cx), 0);
        click(cx, "vault-remove-no");
    }

    set_health(
        &page,
        cx,
        health(current, vec![desk_key(), spare_key()], &[], &apart),
    );
    click(cx, "vault-way-remove-0");
    click(cx, "vault-new-key-ask-0");
    key_says(&page, cx, Some(READY));
    type_into(cx, "vault-pin", PIN);
    let locked = vault(VaultStatus::Locked, ways());
    page.update(cx, |page, cx| page.set_view(locked, cx));
    cx.run_until_parked();
    assert_eq!(typed(&page, cx), 0);
    assert!(!shown(cx, "vault-form-new-key-answer") && !shown(cx, "vault-form-remove"));
}

/// No key has to answer there, and each can: the form offers it and keeps
/// its fields. Fails if the user is sent away from the form for it.
#[gpui::test]
fn keeping_only_some_ways_offers_the_keys_that_are_here(cx: &mut TestAppContext) {
    let ways = vec![master_way(), desk_key(), spare_key()];
    let (page, cx, events) = open(cx, vault(VaultStatus::Unlocked, ways));
    let current = VaultLayout::Current;
    let both = health(current, vec![desk_key(), spare_key()], &[], &[]);
    set_health(&page, cx, both);
    click(cx, "vault-keep-only");
    assert!(shown(cx, "vault-keep-only-answer-first") && shown(cx, "vault-new-key-ask-1"));
    assert!(shown(cx, "vault-proof-master") && shown(cx, "vault-keep-only-yes"));

    // The key that is to prove has not answered: its action is at hand.
    click(cx, "vault-proof-key-0");
    key_says(&page, cx, Some(READY));
    assert!(shown(cx, "vault-keep-only-lack") && shown(cx, "vault-new-key-ask-0"));
    send_the_first_key(&page, cx, &events, DESK);
    answered(
        &page,
        cx,
        health(current, vec![spare_key()], &[DESK], &[]),
    );
    assert!(shown(cx, "vault-form-keep-only"));
    assert!(!shown(cx, "vault-new-key-ask-1"), "only the spare key waits");
}

// Every form, in every state these tests can build.

/// How a form is opened.
#[derive(Debug, Clone, Copy)]
enum Opener {
    /// With this action of the page.
    Click(&'static str),
    /// The second step of adding a key, after another one proved itself.
    Swap,
    /// From the page "AI".
    SealsAnew,
}

/// The name of each form in the code of the page, what it is found by, and
/// what opens it.
const FORMS: [(&str, &str, Opener); 15] = [
    (
        "KeyUnlock",
        "vault-form-key-unlock",
        Opener::Click("vault-way-open-1"),
    ),
    (
        "AddKey",
        "vault-form-add-key",
        Opener::Click("vault-add-key"),
    ),
    ("SwapKey", "vault-form-swap-key", Opener::Swap),
    (
        "RemoveWay",
        "vault-form-remove",
        Opener::Click("vault-way-remove-0"),
    ),
    (
        "RemoveWay",
        "vault-form-remove",
        Opener::Click("vault-way-remove-1"),
    ),
    (
        "KeepOnly",
        "vault-form-keep-only",
        Opener::Click("vault-keep-only"),
    ),
    (
        "ChangePassword",
        "vault-form-change",
        Opener::Click("vault-change-password"),
    ),
    (
        "ChangePassword",
        "vault-form-change",
        Opener::Click("vault-set-master"),
    ),
    (
        "DeleteVault",
        "vault-form-delete",
        Opener::Click("vault-delete-vault"),
    ),
    (
        "Export",
        "vault-form-export",
        Opener::Click("vault-export"),
    ),
    (
        "Import",
        "vault-form-import",
        Opener::Click("vault-import"),
    ),
    (
        "NewKeyAnswer",
        "vault-form-new-key-answer",
        Opener::Click("vault-new-key-ask-0"),
    ),
    (
        "TakeOver",
        "vault-form-take-over",
        Opener::Click("vault-take-over"),
    ),
    ("SealsAnew", "vault-form-seals-anew", Opener::SealsAnew),
    (
        "RecordKeyAnew",
        "vault-form-record-key-anew",
        Opener::Click("vault-record-key-anew"),
    ),
];

/// The actions that send a form.
const SENDS: [&str; 14] = [
    "vault-open-with-key",
    "vault-add-this-key",
    "vault-prove-key",
    "vault-remove-yes",
    "vault-keep-only-yes",
    "vault-change",
    "vault-delete-vault-yes",
    "vault-export-yes",
    "vault-import-read",
    "vault-import-yes",
    "vault-new-key-answer",
    "vault-take-over-yes",
    "vault-seals-anew-yes",
    "vault-record-anew-yes",
];

/// What a form says in the place of that action. Each of these texts says
/// why, and what to do or that Mimir is at it.
const REASONS: [&str; 11] = [
    "vault-keys-waiting",
    "vault-remove-not-apart",
    "vault-keep-only-lack",
    "vault-delete-not-yet",
    "vault-export-nothing",
    "vault-key-asking",
    "vault-key-none",
    "vault-key-unsupported",
    "vault-key-unavailable",
    "vault-reserve",
    "vault-run-limit",
];

/// The variants of `Form`, read from the code of the page: a new form is
/// missing in [`FORMS`] until somebody adds it.
fn forms_of_the_page() -> BTreeSet<String> {
    let code = mimir_testkit::sources::module_code("mimir-ui", "vault_page");
    let (_, rest) = code.split_once("\nenum Form {").expect("the forms");
    let (body, _) = rest.split_once("\n}").expect("the end of the forms");
    body.lines()
        .filter_map(|line| line.strip_prefix("    "))
        .filter(|line| line.starts_with(|first: char| first.is_ascii_uppercase()))
        .map(|line| {
            line.chars()
                .take_while(char::is_ascii_alphanumeric)
                .collect()
        })
        .collect()
}

/// The page anew in this state: nothing open, nothing typed.
fn start(
    page: &Entity<VaultPage>,
    cx: &mut VisualTestContext,
    view: &VaultView,
    health: &VaultHealth,
) {
    page.update(cx, |page, cx| {
        page.set_view(VaultView::default(), cx);
        page.set_view(view.clone(), cx);
        page.set_health(health.clone(), cx);
    });
    cx.run_until_parked();
}

/// Opens a form if this state offers it: whether it did.
fn opens(
    page: &Entity<VaultPage>,
    cx: &mut VisualTestContext,
    view: &VaultView,
    form: &str,
    opener: Opener,
) -> bool {
    match opener {
        Opener::Click(action) => {
            if !shown(cx, action) {
                return false;
            }
            click(cx, action);
        }
        Opener::Swap => {
            if !shown(cx, "vault-add-key") || !view.ways.contains(&desk_key()) {
                return false;
            }
            click(cx, "vault-add-key");
            page.update(cx, |page, cx| page.proof_kept(cx));
            cx.run_until_parked();
        }
        Opener::SealsAnew => {
            if view.status != Some(VaultStatus::Unlocked) {
                return false;
            }
            page.update(cx, |page, cx| page.open_seals_anew(cx));
            cx.run_until_parked();
        }
    }
    assert!(shown(cx, form), "{opener:?} opens {form}");
    true
}

/// Holds that the open form can be sent, or says why not and what comes
/// next.
fn assert_no_dead_end(cx: &mut VisualTestContext, at: &str) {
    if SENDS.iter().any(|send| shown(cx, send)) {
        return;
    }
    let said: Vec<&str> = REASONS
        .into_iter()
        .filter(|reason| shown(cx, reason))
        .collect();
    assert!(!said.is_empty(), "{at}: only the action that leaves it");
    if said.contains(&"vault-key-unavailable") {
        assert!(shown(cx, "vault-answer-not-here"), "{at}: {said:?}");
    }
    if said.contains(&"vault-key-none") || said.contains(&"vault-key-unsupported") {
        assert!(shown(cx, "vault-key-look"), "{at}: {said:?}");
    }
    if said.contains(&"vault-keys-waiting") {
        let next = shown(cx, "vault-new-key-ask-0")
            || said.contains(&"vault-key-asking")
            || said.contains(&"vault-key-unavailable");
        assert!(next, "{at}: keys have to answer, and no action asks them");
    }
}

/// Fails if any form ends with nothing but the action that leaves it, and if
/// a form of the page is missing in [`FORMS`]. To see it fail: have
/// `keys_first_blocks` build its words without `answer_actions`.
#[gpui::test]
fn no_form_that_cannot_be_sent_leaves_the_user_without_a_word(cx: &mut TestAppContext) {
    let ready = |tries, sends| Some(KeyStatus::Ready { tries, sends });
    let keys = [
        Some(KeyStatus::NoKey),
        Some(KeyStatus::NotSupported),
        ready(3, KeySends::NotReserve),
        ready(6, KeySends::NotThisRun),
        ready(4, KeySends::AfterYes),
        // The last but one: the choice of the proof is there with it.
        Some(KeyStatus::Unavailable),
        Some(READY),
    ];
    let all = [DESK, SPARE, THIRD];
    let sets_of_ways = [
        vec![master_way(), desk_key()],
        vec![master_way(), desk_key(), spare_key()],
        vec![desk_key(), spare_key(), third_key()],
    ];
    let mut opened = BTreeSet::new();
    let (page, cx, _events) = open(cx, VaultView::default());
    for ways in sets_of_ways {
        let hardware: Vec<VaultWay> = ways
            .iter()
            .filter(|way| way.kind == VaultWayKind::HardwareKey)
            .cloned()
            .collect();
        let wait = |layout, apart: &[&str]| health(layout, hardware.clone(), &[], apart);
        let states = [
            (VaultStatus::Unlocked, wait(VaultLayout::Old, &[])),
            (VaultStatus::Unlocked, wait(VaultLayout::Current, &[])),
            (VaultStatus::Unlocked, wait(VaultLayout::Current, &all)),
            (
                VaultStatus::Unlocked,
                health(VaultLayout::Current, Vec::new(), &all, &all),
            ),
            (VaultStatus::Locked, wait(VaultLayout::Current, &all)),
        ];
        for (status, stands) in states {
            let stands = VaultHealth {
                record_orphaned: true,
                ..stands
            };
            let view = vault(status, ways.clone());
            for (name, form, opener) in FORMS {
                start(&page, cx, &view, &stands);
                if !opens(&page, cx, &view, form, opener) {
                    continue;
                }
                opened.insert(name.to_owned());
                let at = format!(
                    "{name}, {status:?}, {:?}, {} ways, {} keys to ask, apart: {:?}",
                    stands.layout,
                    ways.len(),
                    stands.keys_to_ask.len(),
                    stands.keys_apart
                );
                assert_no_dead_end(cx, &format!("{at}, as it opens"));
                for key in keys {
                    key_says(&page, cx, key);
                    assert!(shown(cx, form), "{at}, {key:?}: the form is there");
                    assert_no_dead_end(cx, &format!("{at}, {key:?}"));
                }
                // The same with a key as the proof, where that is a choice.
                if shown(cx, "vault-proof-by-master") && shown(cx, "vault-proof-key-0") {
                    click(cx, "vault-proof-key-0");
                    assert_no_dead_end(cx, &format!("{at}, by a key, asked"));
                    for key in keys {
                        key_says(&page, cx, key);
                        assert_no_dead_end(cx, &format!("{at}, by a key, {key:?}"));
                    }
                }
            }
        }
    }
    assert_eq!(opened, forms_of_the_page(), "every form was opened");
}

/// Fails if a run that cannot talk to hardware keys names no key and does
/// not say what it takes.
#[gpui::test]
fn a_run_without_hardware_keys_says_what_the_takeover_takes(cx: &mut TestAppContext) {
    let ways = vec![master_way(), desk_key()];
    let view = VaultView {
        key: Some(KeyStatus::Unavailable),
        ..vault(VaultStatus::Unlocked, ways)
    };
    let (page, cx, _events) = open(cx, view);
    set_health(
        &page,
        cx,
        health(VaultLayout::Old, vec![desk_key()], &[], &[]),
    );
    click(cx, "vault-take-over");
    assert!(shown(cx, "vault-keys-waiting") && !shown(cx, "vault-proof-master"));
    assert!(shown(cx, "vault-key-unavailable") && shown(cx, "vault-answer-not-here"));
    assert!(!shown(cx, "vault-new-key-ask-0") && !shown(cx, "vault-take-over-yes"));
}

/// Fails if a text of this step loses what it has to say, or speaks of "the
/// key for the key" again.
#[test]
fn the_words_say_what_comes_first_and_that_one_comes_back() {
    for key in ["vault.answer_first", "vault.answer_first_stays"] {
        let english = mimir_ui::text(key, "en");
        for part in ["Before this can be confirmed", "once: PIN and a touch", "back here"] {
            assert!(english.contains(part), "{key}, {part}: {english}");
        }
        let german = mimir_ui::text(key, "de");
        for part in ["Bevor du das bestätigen kannst", "PIN und eine Berührung", "wieder hier"] {
            assert!(german.contains(part), "{key}, {part}: {german}");
        }
    }
    for (locale, word) in [("en", "key"), ("de", "Schlüssel")] {
        let action = mimir_ui::text("vault.new_key_ask", locale);
        assert_eq!(action.matches(word).count(), 1, "{locale}: {action}");
        assert!(action.contains("%{name}"), "{locale}: {action}");
    }
}
