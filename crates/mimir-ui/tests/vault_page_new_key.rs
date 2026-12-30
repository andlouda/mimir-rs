//! The page "Vault" and the format of today (`docs/SPEC.md`, "Format 3"):
//! the hardware keys answer for a new key of the vault one at a time
//! before a new master password or a way less is sent, a vault of an
//! older format is taken over only when the user chooses it, and what the
//! index of the vault found is named.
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
const OTHER: &str = "not-the-same-as-the-first";
const PIN: &str = "not-a-real-pin";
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

/// Does what the owner does when it knows how the vault stands.
fn set_health(page: &Entity<VaultPage>, cx: &mut VisualTestContext, health: VaultHealth) {
    page.update(cx, |page, cx| page.set_health(health, cx));
}

/// Does what the owner does when the core answered a key's answer or the
/// takeover.
fn answered(page: &Entity<VaultPage>, cx: &mut VisualTestContext, health: VaultHealth) {
    page.update(cx, |page, cx| page.answered(health, cx));
}

/// Does what the owner does when the core has said what the key says.
fn key_answers(page: &Entity<VaultPage>, cx: &mut VisualTestContext) {
    let view = VaultView {
        key: Some(READY),
        ..page.read_with(cx, |page, _| page.view().clone())
    };
    page.update(cx, |page, cx| page.set_view(view, cx));
}

fn done(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> Option<String> {
    page.read_with(cx, |page, _| page.done())
}

fn problem(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> Option<String> {
    page.read_with(cx, |page, cx| page.problem(cx))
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

fn last(events: &Events) -> Option<VaultPageEvent> {
    events.borrow().last().cloned()
}

/// Has the key of this way answer for the new key, as the user does it:
/// the action in the section of the new key, the PIN once the key has
/// said how it stands, and the action of the form.
fn answer_with_the_key(
    page: &Entity<VaultPage>,
    cx: &mut VisualTestContext,
    events: &Events,
    action: &str,
    way: &str,
) {
    click(cx, action);
    assert!(shown(cx, "vault-form-new-key-answer"));
    // The key is asked how it stands before there is a field for its PIN.
    assert_eq!(last(events), Some(VaultPageEvent::KeyStatusRequested));
    key_answers(page, cx);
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
}

#[gpui::test]
fn a_new_master_password_is_sent_only_after_every_key_answered_for_the_new_key(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx, open_with(vec![master_way(), desk_key()]));
    set_health(
        &page,
        cx,
        health(VaultLayout::Current, vec![desk_key()], &[]),
    );

    // The form says which key still has to answer, and offers no action
    // that the core would refuse.
    click(cx, "vault-change-password");
    assert!(shown(cx, "vault-form-change"));
    assert!(shown(cx, "vault-keys-waiting"));
    assert!(!shown(cx, "vault-change"));
    click(cx, "vault-cancel");

    // The key answers, one touch, from the section of the new key.
    assert!(shown(cx, "vault-new-key"));
    answer_with_the_key(&page, cx, &events, "vault-new-key-ask-0", DESK);
    answered(&page, cx, health(VaultLayout::Current, Vec::new(), &[DESK]));
    assert_eq!(
        done(&page, cx).as_deref(),
        Some("The key answered for the new key of the vault.")
    );
    assert!(shown(cx, &format!("vault-new-key-answered-{DESK}")));
    assert!(!shown(cx, "vault-new-key-ask-0"));

    // Now the change is sent.
    click(cx, "vault-change-password");
    assert!(!shown(cx, "vault-keys-waiting"));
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

    // Should the core still miss an answer (the vault was locked in the
    // meantime), the page says so in plain words.
    page.update(cx, |page, cx| page.refuse(VaultRefusal::KeysNeeded, cx));
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("Every hardware key that stays has to answer for the new key first.")
    );
}

#[gpui::test]
fn removing_a_way_waits_only_for_the_keys_that_stay(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, open_with(vec![master_way(), desk_key(), spare_key()]));
    set_health(
        &page,
        cx,
        health(VaultLayout::Current, vec![desk_key(), spare_key()], &[]),
    );
    // The spare key goes: the desk key has to answer, the spare one not.
    click(cx, "vault-way-remove-2");
    assert!(shown(cx, "vault-form-remove"));
    assert!(shown(cx, "vault-keys-waiting"));
    assert!(!shown(cx, "vault-remove-yes"));
    set_health(
        &page,
        cx,
        health(VaultLayout::Current, vec![spare_key()], &[DESK]),
    );
    assert!(shown(cx, "vault-form-remove"));
    assert!(!shown(cx, "vault-keys-waiting"));
    assert!(shown(cx, "vault-remove-yes"));

    // The core asks for the master password where the vault keeps one.
    page.update(cx, |page, cx| page.refuse(VaultRefusal::MasterNeeded, cx));
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some(
            "The vault keeps its master password, so this needs the master password as the way in."
        )
    );
}

/// In the format of before a new master password changes the vault in place
/// and makes no new key: the page said it did, and what that renews.
///
/// Fails if `new_key_says` or `old_copies_block` does not look at the
/// format.
#[gpui::test]
fn in_the_older_format_only_the_takeover_is_said_to_make_a_new_key(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, open_with(vec![master_way(), desk_key()]));
    for (layout, key, renews) in [
        (VaultLayout::Current, "vault.new_key_explained", true),
        (VaultLayout::Old, "vault.new_key_explained_old", false),
    ] {
        set_health(&page, cx, health(layout, Vec::new(), &[DESK]));
        let says = page.read_with(cx, |page, _| page.new_key_says());
        assert_eq!(says, mimir_ui::text(key, "en"));
        click(cx, "vault-change-password");
        assert!(shown(cx, "vault-old-copies"), "{layout:?}");
        assert_eq!(shown(cx, "vault-new-key-renews"), renews, "{layout:?}");
        click(cx, "vault-cancel");
    }
}

#[gpui::test]
fn a_vault_of_an_older_format_is_taken_over_only_when_the_user_chooses_it(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, open_with(vec![master_way(), desk_key()]));
    // Without word of the format nothing about a takeover is shown.
    assert!(!shown(cx, "vault-takeover"));
    set_health(&page, cx, health(VaultLayout::Old, vec![desk_key()], &[]));

    // The section says what is missing, what the takeover does, what it
    // needs, and that Mimir never does it by itself. Nothing was asked of
    // the owner for it.
    for part in [
        "vault-takeover",
        "vault-takeover-missing",
        "vault-takeover-does",
        "vault-takeover-needs",
        "vault-takeover-never-alone",
        "vault-take-over",
    ] {
        assert!(shown(cx, part), "{part}");
    }
    assert!(!events
        .borrow()
        .iter()
        .any(|event| matches!(event, VaultPageEvent::TakeOverRequested { .. })));

    // Its form waits for the key first.
    click(cx, "vault-take-over");
    assert!(shown(cx, "vault-form-take-over"));
    assert!(shown(cx, "vault-keys-waiting"));
    assert!(!shown(cx, "vault-take-over-yes"));
    click(cx, "vault-take-over-no");

    answer_with_the_key(&page, cx, &events, "vault-new-key-ask-0", DESK);
    answered(&page, cx, health(VaultLayout::Old, Vec::new(), &[DESK]));

    // With the master password as the way in, it is sent once confirmed.
    click(cx, "vault-take-over");
    assert!(!shown(cx, "vault-keys-waiting"));
    type_into(cx, "vault-proof-master", MASTER);
    // Enter does not take a vault over: it goes to the answer that keeps.
    cx.simulate_keystrokes("enter");
    assert!(!events
        .borrow()
        .iter()
        .any(|event| matches!(event, VaultPageEvent::TakeOverRequested { .. })));
    click(cx, "vault-take-over-yes");
    assert_eq!(
        last(&events),
        Some(VaultPageEvent::TakeOverRequested {
            proof: VaultProof::Master {
                master: secret(MASTER),
            },
        })
    );

    // Done: the page says so, and offers the takeover no more.
    answered(&page, cx, health(VaultLayout::Current, Vec::new(), &[]));
    assert_eq!(
        done(&page, cx).as_deref(),
        Some("The vault is taken over: it has a new key, and every secret read back from it.")
    );
    assert!(!shown(cx, "vault-takeover"));
    assert!(!shown(cx, "vault-form-take-over"));
}

#[gpui::test]
fn a_takeover_that_failed_says_so_and_changes_nothing_on_the_page(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, open_with(vec![master_way()]));
    set_health(&page, cx, health(VaultLayout::Old, Vec::new(), &[]));
    click(cx, "vault-take-over");
    type_into(cx, "vault-proof-master", MASTER);
    click(cx, "vault-take-over-yes");
    assert!(matches!(
        last(&events),
        Some(VaultPageEvent::TakeOverRequested { .. })
    ));
    page.update(cx, |page, cx| page.refuse(VaultRefusal::Inconsistent, cx));
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("The list of secrets and the secrets on disk do not agree. No new key of the vault was made. If the vault is locked, open it first: then this page names what is missing and what a new key would give up for good.")
    );
    // The form is still there, and the old format with it.
    assert!(shown(cx, "vault-form-take-over"));
    assert_eq!(done(&page, cx), None);
}

#[gpui::test]
fn what_the_index_found_is_named_secret_by_secret(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, open_with(vec![master_way()]));
    assert!(!shown(cx, "vault-health"));
    let mut found = health(VaultLayout::Current, Vec::new(), &[]);
    found.missing = vec!["ssh/0123456789abcdef0123456789abcdef/login".to_owned()];
    found.rolled_back = vec!["ssh/0123456789abcdef0123456789abcdef/jump".to_owned()];
    found.foreign = vec!["ssh/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/login".to_owned()];
    found.deleted_while_locked = vec!["ssh/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/jump".to_owned()];
    set_health(&page, cx, found);
    for part in [
        "vault-health",
        "vault-problem-missing",
        "vault-problem-rolled-back",
        "vault-problem-foreign",
        "vault-problem-deleted-locked",
    ] {
        assert!(shown(cx, part), "{part}");
    }
}

/// Finding V-M2 of the audit of the vault (25 December 2026): a hardware
/// key whose PIN is not known to be part of what opens the vault is named
/// on the page, with what that means and what helps; a key that binds its
/// PIN is not named.
///
/// Fails if `VaultPage::pin_says` does not name the keys of
/// `VaultHealth::keys_without_pin`, or if `pin_blocks` is not part of the
/// page of an open vault.
#[gpui::test]
fn a_key_whose_pin_is_not_bound_is_named_on_the_page(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, open_with(vec![master_way(), desk_key(), spare_key()]));
    // Every key binds its PIN: nothing is said.
    set_health(&page, cx, health(VaultLayout::Current, Vec::new(), &[]));
    assert_eq!(page.read_with(cx, |page, _| page.pin_says()), None);
    assert!(!shown(cx, "vault-keys-without-pin"));

    set_health(
        &page,
        cx,
        VaultHealth {
            keys_without_pin: vec![spare_key()],
            ..health(VaultLayout::Current, Vec::new(), &[])
        },
    );
    let says = page
        .read_with(cx, |page, _| page.pin_says())
        .expect("the key is named");
    assert!(says.contains("Spare key"), "{says}");
    assert!(!says.contains("Desk key"), "{says}");
    assert!(shown(cx, "vault-keys-without-pin"));
    // A way whose head says something else than the vault keeps: named as
    // changed (VH-M2 of the review of 25 December 2026). Fails if
    // `VaultPage::pin_changed_says` does not name `keys_pin_changed`.
    assert_eq!(page.read_with(cx, |page, _| page.pin_changed_says()), None);
    set_health(
        &page,
        cx,
        VaultHealth {
            keys_pin_changed: vec![desk_key()],
            ..health(VaultLayout::Current, Vec::new(), &[])
        },
    );
    let changed = page
        .read_with(cx, |page, _| page.pin_changed_says())
        .expect("the changed way is named");
    assert!(changed.contains("Desk key"), "{changed}");
    assert!(shown(cx, "vault-keys-pin-changed"));
    // A head whose ways are others than the vault keeps is said. Fails if
    // `VaultPage::ways_changed_says` says nothing for `ways_changed`.
    assert_eq!(page.read_with(cx, |page, _| page.ways_changed_says()), None);
    set_health(
        &page,
        cx,
        VaultHealth {
            ways_changed: true,
            ..health(VaultLayout::Current, Vec::new(), &[])
        },
    );
    assert_eq!(
        page.read_with(cx, |page, _| page.ways_changed_says()),
        Some(mimir_ui::text("vault.ways_changed", "en"))
    );
    assert!(shown(cx, "vault-ways-changed"));
    // Second review, VH2-M5 and VH2-M2: a change that broke off and a
    // record that is gone are each said as what they are, and the way that
    // differs is named. Fails if `VaultPage::ways_stand_says` or the names
    // in `ways_changed_says` are missing.
    set_health(
        &page,
        cx,
        VaultHealth {
            ways_changed: true,
            ways_differing: vec![desk_key()],
            ..health(VaultLayout::Current, Vec::new(), &[])
        },
    );
    let differing = page
        .read_with(cx, |page, _| page.ways_changed_says())
        .expect("said");
    assert!(differing.contains("Desk key"), "{differing}");
    // Third review, VH3-M1: while the ways read "changed", the form that
    // adds a key shows the list it confirms. Fails if
    // `VaultPage::ways_confirm_says` says nothing then, or says something
    // while nothing differs.
    let confirm = page
        .read_with(cx, |page, _| page.ways_confirm_says())
        .expect("the list to confirm");
    assert!(confirm.contains("Desk key"), "{confirm}");
    assert_eq!(page.read_with(cx, |page, _| page.ways_stand_says()), None);
    for (interrupted, unvouched, key) in [
        (true, false, "vault.ways_interrupted"),
        (false, true, "vault.ways_unvouched"),
    ] {
        set_health(
            &page,
            cx,
            VaultHealth {
                ways_interrupted: interrupted,
                ways_unvouched: unvouched,
                ..health(VaultLayout::Current, Vec::new(), &[])
            },
        );
        assert_eq!(
            page.read_with(cx, |page, _| page.ways_stand_says()),
            Some(mimir_ui::text(key, "en"))
        );
        assert_eq!(page.read_with(cx, |page, _| page.ways_changed_says()), None);
        assert_eq!(page.read_with(cx, |page, _| page.ways_confirm_says()), None);
        assert!(shown(cx, "vault-ways-stand"));
    }
    // A key that only says so of itself is named as that (VH-M1). Fails if
    // `VaultPage::pin_claimed_says` does not name `keys_pin_claimed`.
    assert_eq!(page.read_with(cx, |page, _| page.pin_claimed_says()), None);
    set_health(
        &page,
        cx,
        VaultHealth {
            keys_pin_claimed: vec![spare_key()],
            ..health(VaultLayout::Current, Vec::new(), &[])
        },
    );
    let claimed = page
        .read_with(cx, |page, _| page.pin_claimed_says())
        .expect("the key is named");
    assert!(claimed.contains("Spare key"), "{claimed}");
    assert!(shown(cx, "vault-keys-pin-claimed"));
    // What it means and what helps, in both languages.
    for locale in ["de", "en"] {
        let text = mimir_ui::text("vault.keys_without_pin", locale);
        for part in ["PIN", "credProtect", "%{names}"] {
            assert!(text.contains(part), "{part} in {locale}: {text}");
        }
    }
}

/// Review of 25 December 2026, "ways this could lock a user out", 2: an
/// orphaned record is said on the page of the open vault, with the action
/// that makes its key anew; the form says what is lost before anything is
/// sent, and asks for a proof.
///
/// Fails if `record_orphaned_blocks` is not part of the page of an open
/// vault, if the action sends something by itself, or if the form does not
/// say what becomes unreadable.
#[gpui::test]
fn an_orphaned_record_offers_to_make_its_key_anew_and_says_what_is_lost(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, open_with(vec![master_way()]));
    set_health(&page, cx, health(VaultLayout::Current, Vec::new(), &[]));
    assert!(!shown(cx, "vault-record-orphaned"));
    assert!(!shown(cx, "vault-record-key-anew"));

    set_health(
        &page,
        cx,
        VaultHealth {
            record_orphaned: true,
            ..health(VaultLayout::Current, Vec::new(), &[])
        },
    );
    assert!(shown(cx, "vault-record-orphaned"));
    let sent_before = events.borrow().len();
    click(cx, "vault-record-key-anew");
    // The form of its own (second review, VH2-M4), and nothing sent yet:
    // it says nothing about the seals. Fails if the action opens the form
    // that makes the seals anew.
    assert!(shown(cx, "vault-form-record-key-anew"));
    assert!(!shown(cx, "vault-form-seals-anew"));
    assert!(!shown(cx, "vault-seals-anew-does"));
    assert!(shown(cx, "vault-record-anew-does"));
    assert_eq!(
        events.borrow().len(),
        sent_before,
        "nothing is sent by the action"
    );
    assert!(page.read_with(cx, |page, _| page.record_orphaned()));
    // Third review, VH3-M4 and VH3-M3: what a new key of the vault would
    // make final is said before a form is sent, and marks of isolation
    // that do not read have their way out named. Fails if
    // `VaultPage::gives_up_says` or `marks_unreadable_says` says nothing
    // for `new_key_gives_up`, or something while it is empty.
    assert_eq!(page.read_with(cx, |page, _| page.gives_up_says()), None);
    assert_eq!(
        page.read_with(cx, |page, _| page.marks_unreadable_says()),
        None
    );
    set_health(
        &page,
        cx,
        VaultHealth {
            new_key_gives_up: vec![
                mimir_proto::VaultGivenUp::Seals,
                mimir_proto::VaultGivenUp::IsolationMarks,
            ],
            ..health(VaultLayout::Current, Vec::new(), &[])
        },
    );
    let given_up = page
        .read_with(cx, |page, _| page.gives_up_says())
        .expect("said");
    assert!(given_up.contains(&mimir_ui::text("vault.gives_up_seals", "en")));
    assert!(given_up.contains(&mimir_ui::text("vault.gives_up_marks", "en")));
    assert!(!given_up.contains(&mimir_ui::text("vault.gives_up_record", "en")));
    assert_eq!(
        page.read_with(cx, |page, _| page.marks_unreadable_says()),
        Some(mimir_ui::text("vault.marks_unreadable", "en"))
    );
    assert!(shown(cx, "vault-marks-unreadable"));
    // What was set aside by the act is said afterwards (VH2-M3). Fails if
    // `VaultPage::set_aside_says` says nothing for `record_set_aside`.
    assert_eq!(page.read_with(cx, |page, _| page.set_aside_says()), None);
    set_health(
        &page,
        cx,
        VaultHealth {
            record_set_aside: 2,
            ..health(VaultLayout::Current, Vec::new(), &[])
        },
    );
    let aside = page
        .read_with(cx, |page, _| page.set_aside_says())
        .expect("said");
    assert!(aside.contains('2'), "{aside}");
    for locale in ["de", "en"] {
        let does = mimir_ui::text("vault.record_anew_does", locale);
        assert!(
            does.contains("never be opened") || does.contains("nie mehr öffnen"),
            "{locale}: {does}"
        );
        let way_out = mimir_ui::text("record.key_orphaned", locale);
        assert!(
            !way_out.contains("delete the vault") && !way_out.contains("lösche den Tresor"),
            "{locale}: {way_out}"
        );
    }
}
