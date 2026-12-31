//! Every form of the page "Vault" in a narrow window, at the usual and at
//! the largest text size, in German and in English: no field and no button
//! runs past the right edge, no field is squeezed to nothing, and every
//! button is at least as wide as its words.
//!
//! The room is that of a small laptop screen split in two with the sidebar
//! shown. The page builds its form rows from `page::form_row` and
//! `page::beside`: where a value has no room beside its name it goes under
//! it, and a button beside a field goes under the field.
//!
//! This file has one test, because it sets the language of the program for
//! the whole process; nothing else may run beside it.

use gpui::{px, size, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext};
use mimir_proto::{
    KeySends, KeyStatus, SecretSlot, VaultHealth, VaultLayout, VaultMemory, VaultStatus, VaultWay,
    VaultWayKind,
};
use mimir_ui::theme::{self, TextSize, PAD, SIDEBAR_WIDTH, TEXT_SIZE};
use mimir_ui::vault_page::{self, ImportHolds, KeptRow, VaultPage, VaultView};

/// The room the page has: a window of 640 pixels with the sidebar beside
/// the page.
const ROOM: f32 = 640. - SIDEBAR_WIDTH;
/// Tall enough for every form with what follows it.
const TALL: f32 = 4000.;
/// The least a field keeps, in characters of the terminal's type: less is
/// no field to type into.
const FIELD_LEAST: f32 = 10.;

const MASTER: &str = "not-a-real-master-password";
const PASSPHRASE: &str = "not-a-real-export-passphrase";
const EXPORT_FILE: &str = "/home/someone/backup.mimir-export";
const VAULT: &str = "vault";

fn master_way() -> VaultWay {
    VaultWay {
        id: "w-master".to_owned(),
        kind: VaultWayKind::MasterPassword,
        name: String::new(),
    }
}

fn kept() -> Vec<KeptRow> {
    vec![
        KeptRow {
            profile: "p-build".to_owned(),
            name: Some("Build server".to_owned()),
            slot: SecretSlot::Login,
            hop: None,
        },
        KeptRow {
            profile: "p-lab".to_owned(),
            name: Some("Lab".to_owned()),
            slot: SecretSlot::Jump,
            hop: None,
        },
    ]
}

/// A vault in this state with two secrets and a master password.
fn vault(status: VaultStatus) -> VaultView {
    VaultView {
        status: Some(status),
        kept: kept(),
        directory: Some("/home/someone/.local/share/mimir-rs/vault".into()),
        name: VAULT.to_owned(),
        ways: vec![master_way()],
        key: Some(KeyStatus::Ready {
            tries: 8,
            sends: KeySends::Freely,
        }),
        ..VaultView::default()
    }
}

fn not_set_up() -> VaultView {
    VaultView {
        status: Some(VaultStatus::NotSetUp),
        ..VaultView::default()
    }
}

/// How a vault of today's format stands that knows of these keys that they
/// are different devices.
fn health(keys_apart: Vec<String>) -> VaultHealth {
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
        keys_apart,
        record_orphaned: false,
        ways_changed: false,
        ways_interrupted: false,
        ways_unvouched: false,
        ways_differing: Vec::new(),
        record_set_aside: 0,
        new_key_gives_up: Vec::new(),
    }
}

/// The page alone in a window of [`ROOM`], at this text size.
fn open_narrow(
    cx: &mut TestAppContext,
    view: VaultView,
    text_size: u32,
) -> (Entity<VaultPage>, &mut VisualTestContext) {
    cx.update(vault_page::init);
    let (page, cx) =
        cx.add_window_view(|_window, cx| VaultPage::new(view, Some(VaultMemory::PROTECTED), cx));
    let text_size = TextSize::from_pixels(text_size).expect("a step");
    cx.update(|window, _| theme::apply_text_size(text_size, window));
    cx.simulate_resize(size(px(ROOM), px(TALL)));
    cx.run_until_parked();
    (page, cx)
}

fn bounds_if_any(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(selector)
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    bounds_if_any(cx, selector).unwrap_or_else(|| panic!("the page shows no {selector}"))
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let middle = bounds(cx, selector).center();
    cx.simulate_click(middle, Modifiers::none());
    cx.run_until_parked();
}

fn type_into(cx: &mut VisualTestContext, field: &str, text: &str) {
    click(cx, field);
    cx.simulate_input(text);
    cx.run_until_parked();
}

/// How wide a text of so many characters is in the type of the page at this
/// scale: the text system of the tests gives every character of the
/// terminal's type six tenths of the size of the type.
fn text_width(text: &str, scale: f32) -> f32 {
    text.chars().count() as f32 * 0.6 * TEXT_SIZE * scale
}

/// Holds that these fields and buttons lie within the room, that no field
/// is squeezed to nothing, and that every button is at least as wide as
/// its words with the room beside them.
fn assert_fits(
    cx: &mut VisualTestContext,
    at: &str,
    locale: &str,
    fields: &[&str],
    buttons: &[(&str, &str)],
) {
    let scale = cx.update(|window, _| theme::scale(window));
    let edge = px(ROOM) + px(0.5);
    for field in fields {
        let painted = bounds(cx, field);
        assert!(
            painted.left() >= px(0.) && painted.right() <= edge,
            "{at}: the field {field} runs past the edge: {painted:?}"
        );
        let least = FIELD_LEAST * 0.6 * TEXT_SIZE * scale;
        assert!(
            f32::from(painted.size.width) >= least - 0.5,
            "{at}: the field {field} is squeezed: {painted:?}"
        );
    }
    for (button, key) in buttons {
        let words = mimir_ui::text(key, locale);
        let painted = bounds(cx, button);
        assert!(
            painted.left() >= px(0.) && painted.right() <= edge,
            "{at}: the button {button} (\"{words}\") runs past the edge: {painted:?}"
        );
        let wide = text_width(&words, scale) + 2. * PAD * scale;
        assert!(
            f32::from(painted.size.width) >= wide - 0.5,
            "{at}: the button {button} (\"{words}\") is cut: {painted:?}"
        );
    }
}

#[gpui::test]
fn every_form_of_the_vault_fits_a_narrow_window_at_every_text_size_in_both_languages(
    cx: &mut TestAppContext,
) {
    for locale in ["de", "en"] {
        rust_i18n::set_locale(locale);
        for text_size in [14, 20] {
            let at = |form: &str| format!("{form} ({locale}, size {text_size})");

            // Each form in a window of its own: one form cannot hide
            // another's fault.

            // A locked vault: the master password and the action behind it.
            {
                let (_page, cx) = open_narrow(cx, vault(VaultStatus::Locked), text_size);
                assert_fits(
                    cx,
                    &at("unlock"),
                    locale,
                    &["vault-master"],
                    &[("vault-unlock", "vault.unlock")],
                );
            }

            // No vault yet: the new master password twice.
            {
                let (_page, cx) = open_narrow(cx, not_set_up(), text_size);
                assert_fits(
                    cx,
                    &at("set up"),
                    locale,
                    &["vault-master", "vault-master-again"],
                    &[("vault-set-up", "vault.set_up")],
                );
            }

            // Export.
            {
                let (_page, cx) = open_narrow(cx, vault(VaultStatus::Unlocked), text_size);
                click(cx, "vault-export");
                assert_fits(
                    cx,
                    &at("export"),
                    locale,
                    &[
                        "vault-file",
                        "vault-passphrase",
                        "vault-passphrase-again",
                        "vault-proof-master",
                    ],
                    &[
                        ("vault-export-yes", "vault.export_yes"),
                        ("vault-cancel", "vault.cancel"),
                    ],
                );
            }

            // Import: the file and its passphrase, then what it holds.
            {
                let (page, cx) = open_narrow(cx, vault(VaultStatus::Unlocked), text_size);
                click(cx, "vault-import");
                assert_fits(
                    cx,
                    &at("import"),
                    locale,
                    &["vault-file", "vault-passphrase"],
                    &[
                        ("vault-import-read", "vault.import_read"),
                        ("vault-cancel", "vault.cancel"),
                    ],
                );
                type_into(cx, "vault-file", EXPORT_FILE);
                type_into(cx, "vault-passphrase", PASSPHRASE);
                click(cx, "vault-import-read");
                let holds = ImportHolds {
                    new: vec!["ssh/p-new/login".to_owned()],
                    same: Vec::new(),
                    conflicts: vec!["ssh/p-lab/jump".to_owned()],
                };
                page.update(cx, |page, cx| page.show_import(holds, cx));
                cx.run_until_parked();
                assert_fits(
                    cx,
                    &at("import, read"),
                    locale,
                    &["vault-passphrase"],
                    &[
                        ("vault-import-yes", "vault.import_yes"),
                        ("vault-cancel", "vault.cancel"),
                    ],
                );
                let choice = bounds(cx, "vault-conflict-0");
                assert!(
                    choice.left() >= px(0.) && choice.right() <= px(ROOM) + px(0.5),
                    "{}: {choice:?}",
                    at("import, a conflict")
                );
            }

            // Changing the master password.
            {
                let (_page, cx) = open_narrow(cx, vault(VaultStatus::Unlocked), text_size);
                click(cx, "vault-change-password");
                assert_fits(
                    cx,
                    &at("change"),
                    locale,
                    &["vault-old", "vault-new", "vault-new-again"],
                    &[
                        ("vault-change", "vault.form_change"),
                        ("vault-cancel", "vault.cancel"),
                    ],
                );
            }

            // Why the master password stays, where the keys are known apart
            // and where not, and the form that removes it: no sentence and
            // no button past the edge.
            for apart in [false, true] {
                let mut view = vault(VaultStatus::Unlocked);
                view.ways
                    .extend(["Desk key", "Spare key"].map(|name| VaultWay {
                        id: format!("w-{name}"),
                        kind: VaultWayKind::HardwareKey,
                        name: name.to_owned(),
                    }));
                let known = if apart {
                    view.ways.iter().map(|way| way.id.clone()).collect()
                } else {
                    Vec::new()
                };
                let (page, cx) = open_narrow(cx, view, text_size);
                page.update(cx, |page, cx| page.set_health(health(known), cx));
                cx.run_until_parked();
                assert_fits(cx, &at("recommendation"), locale, &[], &[]);
                let inside = |cx: &mut VisualTestContext, part: &str| {
                    let painted = bounds(cx, part);
                    assert!(
                        painted.left() >= px(0.) && painted.right() <= px(ROOM) + px(0.5),
                        "{}: {part}: {painted:?}",
                        at("recommendation")
                    );
                };
                if !apart {
                    inside(cx, "vault-advice-keys-not-apart");
                    click(cx, "vault-way-remove-0");
                    inside(cx, "vault-remove-not-apart");
                    continue;
                }
                inside(cx, "vault-advice-remove-master");
                for index in 0..3 {
                    inside(cx, &format!("vault-way-says-{index}"));
                }
                click(cx, "vault-way-remove-0");
                inside(cx, "vault-remove-key-lost");
                assert_fits(
                    cx,
                    &at("remove the master password"),
                    locale,
                    &["vault-proof-master"],
                    &[
                        ("vault-remove-yes", "vault.remove_yes"),
                        ("vault-remove-no", "vault.keep"),
                    ],
                );
            }

            // A vault with keys only: a key in two steps, and a master
            // password, both on the proof of a key.
            {
                let mut view = vault(VaultStatus::Unlocked);
                view.ways = ["Desk key", "Spare key"]
                    .map(|name| VaultWay {
                        id: format!("w-{name}"),
                        kind: VaultWayKind::HardwareKey,
                        name: name.to_owned(),
                    })
                    .to_vec();
                let ready = view.key;
                let (page, cx) = open_narrow(cx, view, text_size);
                let key_answers = |page: &Entity<VaultPage>, cx: &mut VisualTestContext| {
                    page.update(cx, |page, cx| {
                        let view = VaultView {
                            key: ready,
                            ..page.view().clone()
                        };
                        page.set_view(view, cx);
                    });
                    cx.run_until_parked();
                };
                assert_fits(
                    cx,
                    &at("keys only"),
                    locale,
                    &[],
                    &[
                        ("vault-add-key", "vault.add_key"),
                        ("vault-set-master", "vault.set_master"),
                    ],
                );
                click(cx, "vault-set-master");
                key_answers(&page, cx);
                assert_fits(
                    cx,
                    &at("set a master password"),
                    locale,
                    &["vault-proof-pin", "vault-new", "vault-new-again"],
                    &[
                        ("vault-change", "vault.set_master"),
                        ("vault-cancel", "vault.cancel"),
                    ],
                );
                click(cx, "vault-cancel");
                click(cx, "vault-add-key");
                key_answers(&page, cx);
                assert_fits(
                    cx,
                    &at("a new key, first step"),
                    locale,
                    &["vault-proof-pin"],
                    &[
                        ("vault-prove-key", "vault.prove_key"),
                        ("vault-cancel", "vault.cancel"),
                    ],
                );
                page.update(cx, |page, cx| page.proof_kept(cx));
                key_answers(&page, cx);
                assert_fits(
                    cx,
                    &at("a new key, second step"),
                    locale,
                    &["vault-key-name", "vault-pin"],
                    &[
                        ("vault-add-this-key", "vault.add_this_key"),
                        ("vault-cancel", "vault.cancel"),
                    ],
                );
            }

            // Keeping only the ways that are here: the master password
            // stays, a key with a long name goes.
            {
                let mut view = vault(VaultStatus::Unlocked);
                view.ways.push(VaultWay {
                    id: "w-lost".to_owned(),
                    kind: VaultWayKind::HardwareKey,
                    name: "The key that was lost on the way home".to_owned(),
                });
                let (page, cx) = open_narrow(cx, view, text_size);
                page.update(cx, |page, cx| page.set_health(health(Vec::new()), cx));
                cx.run_until_parked();
                click(cx, "vault-keep-only");
                assert_fits(
                    cx,
                    &at("keep only"),
                    locale,
                    &["vault-proof-master", "vault-new", "vault-new-again"],
                    &[
                        ("vault-keep-only-yes", "vault.keep_only_yes"),
                        ("vault-cancel", "vault.cancel"),
                    ],
                );
                for part in [
                    "vault-keep-only-about",
                    "vault-keep-only-way-0",
                    "vault-keep-only-way-1",
                    "vault-keep-only-warning",
                ] {
                    let painted = bounds(cx, part);
                    assert!(
                        painted.left() >= px(0.) && painted.right() <= px(ROOM) + px(0.5),
                        "{}: {part}: {painted:?}",
                        at("keep only")
                    );
                }
                let said = page
                    .read_with(cx, |page, cx| page.keep_only_warning(cx))
                    .expect("a key goes");
                assert!(said.contains("lost on the way home"), "{locale}: {said}");
            }

            // The takeover while keys still have to answer: the sentence and
            // the action of each key, also of one with a long name.
            {
                let mut view = vault(VaultStatus::Unlocked);
                let keys = ["Desk key", "The spare key in the safe"].map(|name| VaultWay {
                    id: format!("w-{name}"),
                    kind: VaultWayKind::HardwareKey,
                    name: name.to_owned(),
                });
                view.ways.extend(keys.clone());
                let stands = VaultHealth {
                    layout: VaultLayout::Old,
                    keys_to_ask: keys.to_vec(),
                    ..health(Vec::new())
                };
                let (page, cx) = open_narrow(cx, view, text_size);
                page.update(cx, |page, cx| page.set_health(stands, cx));
                cx.run_until_parked();
                click(cx, "vault-take-over");
                assert_fits(
                    cx,
                    &at("take over, keys first"),
                    locale,
                    &[],
                    &[("vault-take-over-no", "vault.takeover_no")],
                );
                for part in [
                    "vault-keys-waiting",
                    "vault-new-key-ask-0",
                    "vault-new-key-ask-1",
                ] {
                    let painted = bounds(cx, part);
                    assert!(
                        painted.left() >= px(0.) && painted.right() <= px(ROOM) + px(0.5),
                        "{}: {part}: {painted:?}",
                        at("take over, keys first")
                    );
                }
            }

            // Deleting the vault, with what arms it typed.
            {
                let (_page, cx) = open_narrow(cx, vault(VaultStatus::Unlocked), text_size);
                click(cx, "vault-delete-vault");
                type_into(cx, "vault-proof-master", MASTER);
                type_into(cx, "vault-delete-name-field", VAULT);
                assert_fits(
                    cx,
                    &at("delete"),
                    locale,
                    &["vault-proof-master", "vault-delete-name-field"],
                    &[
                        ("vault-delete-vault-yes", "vault.delete_vault_yes"),
                        ("vault-delete-vault-no", "vault.delete_vault_no"),
                    ],
                );
            }
        }
    }
    rust_i18n::set_locale("en");
}
