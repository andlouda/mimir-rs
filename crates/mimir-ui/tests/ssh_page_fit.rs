//! The editor of the page "SSH" in the room a page has in a small window
//! (640 pixels with the sidebar) and in a usual one (1200 pixels), at text
//! size 14 and 20, in German and in English: nothing of the form runs past
//! the right edge of the page, no button is narrower than its words, a
//! field is never squeezed away, and a question in the form is read whole.
//!
//! The language of the program is one for the whole process. Every test of
//! this file sets it, and they take turns through [`LANGUAGE`], so that no
//! test reads words of a language another one has just set.

use std::sync::{Mutex, MutexGuard};

use gpui::{px, size, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext};
use mimir_proto::ssh::{SshKeyInfo, SshKeyKind, SshLogin, SshProfile, SshPurpose};
use mimir_ui::ssh_page::{self, SshPage};
use mimir_ui::theme::{self, TextSize, INDENT, PAD, SIDEBAR_WIDTH, TEXT_LINE, TEXT_SIZE};

/// Held while a test has set the language and reads its words.
static LANGUAGE: Mutex<()> = Mutex::new(());

fn language(locale: &str) -> MutexGuard<'static, ()> {
    // A test that failed while holding it leaves nothing half done: the
    // language is set anew by the next.
    let guard = LANGUAGE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    rust_i18n::set_locale(locale);
    guard
}

/// The room the page has in a small laptop window with the sidebar shown.
const NARROW_ROOM: f32 = 640. - SIDEBAR_WIDTH;
/// And in a window of the usual size.
const USUAL_ROOM: f32 = 1200. - SIDEBAR_WIDTH;
/// Tall enough for the whole editor at the largest text.
const HEIGHT: f32 = 3200.;
/// Half a pixel for rounding.
const SLACK: f32 = 0.5;

const VAULT_KEY: &str = "0123456789abcdef0123456789abcdef"; // gitleaks:allow (test dummy, an id of no key)
const HARDWARE_KEY: &str = "fedcba9876543210fedcba9876543210"; // gitleaks:allow (test dummy, an id of no key)

/// A key in the vault and one on a hardware key, as the core lists them.
/// The lines are made up and no keys of anyone.
fn ssh_keys() -> Vec<SshKeyInfo> {
    let key = |id: &str, name: &str, kind, line: &str| SshKeyInfo {
        id: id.to_owned(),
        name: name.to_owned(),
        kind,
        fingerprint: format!("SHA256:{}", "A".repeat(43)),
        public_key: line.to_owned(),
        install_command: format!("printf '%s\\n' '{line}' >> ~/.ssh/authorized_keys"),
        standing: mimir_proto::ssh::SshKeyStanding::Checked,
    };
    vec![
        key(
            VAULT_KEY,
            "Laptop",
            SshKeyKind::VaultKey,
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI mimir-Laptop", // gitleaks:allow (test dummy, not a key)
        ),
        key(
            HARDWARE_KEY,
            "Stick",
            SshKeyKind::HardwareKey {
                verify_required: true,
            },
            "sk-ssh-ed25519@openssh.com AAAAGnNrLXNzaC1lZDI1NTE5QG9wZW5zc2guY29tAAAAIAkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJAAAABHNzaDo= mimir-Stick", // gitleaks:allow (test dummy, not a key)
        ),
    ]
}

/// Two saved agent hosts, one that logs in with the key in the vault and
/// one with the key on the hardware key.
fn profiles() -> Vec<SshProfile> {
    let profile = |id: &str, login| SshProfile {
        id: id.to_owned(),
        name: "Build server".into(),
        host: "build.example.org".into(),
        user: "deploy".into(),
        purpose: Some(SshPurpose::AgentHost),
        agent_host: true,
        hooks: true,
        login,
        ..SshProfile::default()
    };
    vec![
        profile(
            "p-vault",
            SshLogin::VaultKey {
                key: VAULT_KEY.to_owned(),
                ignore_forward_agent: false,
            },
        ),
        profile(
            "p-hardware",
            SshLogin::HardwareKey {
                key: HARDWARE_KEY.to_owned(),
            },
        ),
    ]
}

/// A window of this width with nothing but the page in it, at this text
/// size, with the editor of the profile with this id open.
fn open_editor<'a>(
    cx: &'a mut TestAppContext,
    room: f32,
    text_size: u32,
    id: &str,
) -> (Entity<SshPage>, &'a mut VisualTestContext) {
    let (page, cx) = cx.add_window_view(|_window, cx| SshPage::new(cx));
    let text_size = TextSize::from_pixels(text_size).expect("a step");
    cx.update(|window, _| theme::apply_text_size(text_size, window));
    cx.simulate_resize(size(px(room), px(HEIGHT)));
    page.update(cx, |page, cx| {
        page.set_profiles(profiles(), Vec::new(), cx);
        page.set_ssh_keys(ssh_keys(), cx);
        page.set_paste_target(true, cx);
    });
    let id = id.to_owned();
    cx.update(|window, cx| page.update(cx, |page, cx| page.edit_profile(&id, window, cx)));
    cx.run_until_parked();
    (page, cx)
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    let name: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(name)
        .unwrap_or_else(|| panic!("the page shows no {selector}"))
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let middle = bounds(cx, selector).center();
    cx.simulate_click(middle, Modifiers::none());
}

/// How wide a text of so many characters is in the type of the page at
/// this scale: the text system of the tests gives every character six
/// tenths of the size of the type.
fn text_width(text: &str, scale: f32) -> f32 {
    text.chars().count() as f32 * 0.6 * TEXT_SIZE * scale
}

/// Says where something lies beyond the main part of the page.
fn within_the_page(at: &str, what: &str, part: Bounds<Pixels>, main: Bounds<Pixels>) {
    assert!(
        f32::from(part.right()) <= f32::from(main.right()) + SLACK
            && f32::from(part.left()) >= f32::from(main.left()) - SLACK,
        "{at}: {what} {part:?} runs past the edge of the page {main:?}"
    );
}

/// A button is whole: as wide as its words and the room inside its frame.
fn whole_button(at: &str, what: &str, part: Bounds<Pixels>, label: &str, scale: f32) {
    let least = text_width(label, scale) + 2. * PAD * scale;
    assert!(
        f32::from(part.size.width) >= least - SLACK,
        "{at}: the button {what} \"{label}\" is cut: {part:?}, it needs {least}"
    );
}

/// The parts of the editor that are checked with a key of each kind: what
/// a profile with a key of Mimir's shows, the hooks and the forwards.
const SHARED_FIELDS: [&str; 7] = [
    "ssh-field-name",
    "ssh-field-host",
    "ssh-field-port",
    "ssh-field-user",
    "ssh-field-key-name",
    "ssh-field-forward-local",
    "ssh-field-forward-remote",
];

#[gpui::test]
fn the_login_of_the_editor_fits_a_narrow_window_with_a_key_of_each_kind(cx: &mut TestAppContext) {
    cx.update(ssh_page::init);
    for locale in ["de", "en"] {
        let _language = language(locale);
        for room in [NARROW_ROOM, USUAL_ROOM] {
            for text_size in [14, 20] {
                for (id, make, make_label) in [
                    ("p-vault", "ssh-make-vault-key", "ssh_keys.make_vault"),
                    (
                        "p-hardware",
                        "ssh-make-hardware-key",
                        "ssh_keys.make_hardware",
                    ),
                ] {
                    let (_page, cx) = open_editor(cx, room, text_size, id);
                    let scale = cx.update(|window, _| theme::scale(window));
                    let at = format!("{id}, {locale}, {room} px, size {text_size}");
                    let main = bounds(cx, "ssh-main");

                    // Every field, every key row and every sentence beside a
                    // button stays inside the page.
                    let mut inside = SHARED_FIELDS.to_vec();
                    inside.extend([
                        "ssh-login-keys",
                        "ssh-login-key-0",
                        "ssh-login-key-fingerprint-0",
                        "ssh-hooks-set-up-help",
                        "ssh-test-help",
                    ]);
                    if id == "p-vault" {
                        inside.push("ssh-switch-ignore-forward");
                    }
                    for what in inside {
                        within_the_page(&at, what, bounds(cx, what), main);
                    }

                    // Every button is inside the page and whole.
                    let buttons = [
                        ("ssh-key-into-pane-0", "ssh_keys.into_pane"),
                        ("ssh-key-command-0", "ssh_keys.copy_command"),
                        ("ssh-key-public-0", "ssh_keys.copy_public"),
                        ("ssh-key-delete-0", "ssh.delete"),
                        (make, make_label),
                        ("ssh-test", "ssh.test"),
                        ("ssh-hooks-set-up", "ssh.hooks_set_up"),
                        ("ssh-forward-add", "ssh.forward_add"),
                    ];
                    for (what, key) in buttons {
                        let part = bounds(cx, what);
                        within_the_page(&at, what, part, main);
                        whole_button(&at, what, part, &mimir_ui::text(key, locale), scale);
                    }

                    // The field for the name of a new key keeps room to type
                    // in, whether its button stands beside it or under it.
                    let field = bounds(cx, "ssh-field-key-name");
                    assert!(
                        f32::from(field.size.width) >= INDENT * 8. * scale - SLACK,
                        "{at}: the field of a new key is squeezed: {field:?}"
                    );

                    // The fingerprint breaks at most once, at the largest
                    // text in the narrow window; it is not squeezed into a
                    // column.
                    let fingerprint = bounds(cx, "ssh-login-key-fingerprint-0");
                    assert!(
                        f32::from(fingerprint.size.height) <= 2. * TEXT_LINE * scale + SLACK,
                        "{at}: the fingerprint takes more than two lines: {fingerprint:?}"
                    );

                    // In the narrow window the keys stand under their name
                    // "Key"; in the usual one beside it.
                    let name = bounds(cx, "ssh-login-keys-name");
                    let keys = bounds(cx, "ssh-login-keys");
                    if room == NARROW_ROOM {
                        assert!(
                            f32::from(keys.top()) >= f32::from(name.bottom()) - SLACK,
                            "{at}: the keys {keys:?} are not under their name {name:?}"
                        );
                    } else {
                        assert!(
                            f32::from(keys.left()) >= f32::from(name.right()) - SLACK
                                && keys.top() == name.top(),
                            "{at}: the keys {keys:?} are not beside their name {name:?}"
                        );
                    }
                }
            }
        }
    }
}

#[gpui::test]
fn the_question_before_a_key_is_deleted_is_read_whole(cx: &mut TestAppContext) {
    cx.update(ssh_page::init);
    for locale in ["de", "en"] {
        let _language = language(locale);
        for room in [NARROW_ROOM, USUAL_ROOM] {
            for text_size in [14, 20] {
                let (_page, cx) = open_editor(cx, room, text_size, "p-hardware");
                let scale = cx.update(|window, _| theme::scale(window));
                let at = format!("{locale}, {room} px, size {text_size}");
                click(cx, "ssh-key-delete-0");
                cx.run_until_parked();

                let main = bounds(cx, "ssh-main");
                let question = bounds(cx, "ssh-key-delete-question-0");
                within_the_page(&at, "the question", question, main);
                for answer in ["ssh-key-delete-yes-0", "ssh-key-delete-no-0"] {
                    within_the_page(&at, answer, bounds(cx, answer), main);
                }

                // As many lines as its words need in its width: a question
                // cut with "…" would be one line high.
                let text =
                    mimir_ui::text("ssh_keys.delete_question", locale).replace("%{name}", "Stick");
                let width = f32::from(question.size.width);
                let lines = (0.9 * text_width(&text, scale) / width).ceil().max(2.);
                assert!(
                    // A line is the height of the type rounded to the
                    // raster, up to half a pixel less than the exact one.
                    f32::from(question.size.height) >= lines * (TEXT_LINE * scale - 0.5) - SLACK,
                    "{at}: the question {question:?} is not whole, it needs {lines} lines"
                );
            }
        }
    }
}
