//! The page "Vault": what it shows in each state of the vault, how a master
//! password leaves it, and how a kept secret is deleted.
//!
//! Things are found by the names the page gives them and clicked where it
//! says they are, never at fixed pixel values. What a row or a sentence says
//! is read from the page, which paints from the same values. The tests run
//! in English.
//!
//! No test reads what a field holds: the page hands out how many characters
//! were typed and nothing else. What was typed is known from the event that
//! carries it.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    px, rgb, size, Bounds, Entity, Focusable, Hsla, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, Pixels, Point, TestAppContext, VisualContext, VisualTestContext,
};
use mimir_proto::{SecretSlot, SecretText, VaultStatus};
use mimir_ui::page::{BAND_HEIGHT, MAIN_MAX_WIDTH, RAIL_WIDTH, WIDE_FROM};
use mimir_ui::theme::{INDENT, PAD, ROW_HEIGHT, TEXT};
use mimir_ui::vault_page::{
    self, slot_text, state_text, KeptLine, KeptRow, VaultPage, VaultPageEvent, VaultRefusal,
    VaultView, MIN_MASTER,
};

type Events = Rc<RefCell<Vec<VaultPageEvent>>>;

/// Words that are plainly no master password of anyone.
const MASTER: &str = "not-a-real-master-password";
/// Long enough as well, and another one.
const OTHER: &str = "not-the-same-as-the-first";
/// Fewer characters than a master password needs.
const SHORT: &str = "too-short";

const DIRECTORY: &str = "/home/someone/.local/share/mimir-rs/vault";

/// The widths of the windows of these tests. Neither is a number of its
/// own: they follow from the width from which the pages show their rail.
///
/// A wide window: the notes stand in the rail beside the content.
const WIDE: f32 = WIDE_FROM + 100.;
/// A narrow window: no rail, the notes follow the content.
const NARROW: f32 = WIDE_FROM - 600.;
/// The heights: tall enough for the whole page, and too low for a list of
/// forty secrets.
const TALL: f32 = 2400.;
const LOW: f32 = 320.;

fn secret(text: &str) -> SecretText {
    SecretText::new(text.to_owned())
}

fn row(profile: &str, name: Option<&str>, slot: SecretSlot) -> KeptRow {
    KeptRow {
        profile: profile.to_owned(),
        name: name.map(str::to_owned),
        slot,
    }
}

/// Four secrets as the owner hands them over: one of a profile, both of
/// another, and one of a profile the owner knows nothing of any more.
fn kept() -> Vec<KeptRow> {
    vec![
        row("p-build", Some("Build server"), SecretSlot::Login),
        row("p-lab", Some("Lab"), SecretSlot::Login),
        row("p-lab", Some("Lab"), SecretSlot::Jump),
        row("p-old", None, SecretSlot::Login),
    ]
}

/// This many secrets, each the login of a profile of its own.
fn many(count: usize) -> Vec<KeptRow> {
    (0..count)
        .map(|number| {
            let name = format!("Host {number}");
            row(
                &format!("p-{number}"),
                Some(name.as_str()),
                SecretSlot::Login,
            )
        })
        .collect()
}

/// The page was left this many times, and nothing else was asked for.
fn closed(times: usize) -> Vec<VaultPageEvent> {
    vec![VaultPageEvent::Closed; times]
}

fn in_state(status: VaultStatus, kept: Vec<KeptRow>) -> VaultView {
    VaultView {
        status: Some(status),
        kept,
        directory: Some(PathBuf::from(DIRECTORY)),
    }
}

/// Nobody chose a master password yet.
fn not_set_up() -> VaultView {
    in_state(VaultStatus::NotSetUp, Vec::new())
}

fn locked() -> VaultView {
    in_state(VaultStatus::Locked, kept())
}

fn unlocked() -> VaultView {
    in_state(VaultStatus::Unlocked, kept())
}

/// A run in which the program has no place for a vault.
fn unavailable() -> VaultView {
    VaultView {
        status: Some(VaultStatus::Unavailable),
        kept: Vec::new(),
        directory: None,
    }
}

/// How wide the main part is in a window of this width: what the rail
/// leaves it in a wide window, all of the window in a narrow one, and never
/// more than its measure.
fn main_width_in(window: f32) -> Pixels {
    let room = if window >= WIDE_FROM {
        window - RAIL_WIDTH
    } else {
        window
    };
    px(room.min(MAIN_MAX_WIDTH))
}

/// A window with nothing but the page in it, tall enough for the whole page
/// and wide enough for the notes to stand in the rail. The keyboard is
/// nowhere until a test gives it to the page.
fn open(
    cx: &mut TestAppContext,
    view: VaultView,
) -> (Entity<VaultPage>, &mut VisualTestContext, Events) {
    cx.update(vault_page::init);
    let (page, cx) = cx.add_window_view(|_window, cx| VaultPage::new(view, cx));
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

/// Makes the window too narrow for the rail, and leaves it as tall: the
/// notes then follow the content.
fn make_narrow(cx: &mut VisualTestContext) {
    cx.simulate_resize(size(px(NARROW), px(TALL)));
}

/// Does what the owner does when it knows the state of the vault anew.
fn set(page: &Entity<VaultPage>, cx: &mut VisualTestContext, view: VaultView) {
    page.update(cx, |page, cx| page.set_view(view, cx));
}

/// Does what the owner does when the core refused a request.
fn refuse(page: &Entity<VaultPage>, cx: &mut VisualTestContext, refusal: VaultRefusal) {
    page.update(cx, |page, cx| page.refuse(refusal, cx));
}

fn view_of(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> VaultView {
    page.read_with(cx, |page, _| page.view().clone())
}

/// The rows of the list as the page shows them.
fn lines(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> Vec<KeptLine> {
    page.read_with(cx, |page, _| page.lines())
}

/// Which rows ask whether their secret is really to be deleted.
fn asking(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> Vec<bool> {
    lines(page, cx)
        .into_iter()
        .map(|line| line.asks_delete)
        .collect()
}

/// The sentence that says the state of the vault.
fn state(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> String {
    page.read_with(cx, |page, _| page.state())
}

/// What the page says is wrong, if it says so.
fn problem(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> Option<String> {
    page.read_with(cx, |page, cx| page.problem(cx))
}

/// How many characters the two fields hold: the master password, and the
/// same again.
fn typed(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> [usize; 2] {
    page.read_with(cx, |page, cx| page.typed(cx))
}

/// A text of the page with the fewest characters of a master password in
/// the place of its number.
fn with_count(key: &str) -> String {
    mimir_ui::text(key, "en").replace("%{count}", &MIN_MASTER.to_string())
}

/// Whether the keyboard is on the page or on something in it.
fn has_keyboard(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| page.focus_handle(cx).contains_focused(window, cx))
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

/// Where the thing with this name was painted, if it was.
fn bounds_if_any(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    // `debug_bounds` wants a name that lives as long as the program.
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(selector)
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    bounds_if_any(cx, selector).unwrap_or_else(|| panic!("the page shows no {selector}"))
}

fn shown(cx: &mut VisualTestContext, selector: &str) -> bool {
    bounds_if_any(cx, selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let middle = bounds(cx, selector).center();
    cx.simulate_click(middle, Modifiers::none());
}

/// A click, and the second press of a double click with its release.
fn double_click_at(cx: &mut VisualTestContext, position: Point<Pixels>) {
    cx.simulate_click(position, Modifiers::none());
    cx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::none(),
        click_count: 2,
    });
}

/// Clicks into a field and types this in the place of what it holds.
/// `field` is the name of the field.
fn type_into(cx: &mut VisualTestContext, field: &str, text: &str) {
    click(cx, field);
    cx.simulate_keystrokes("ctrl-a");
    if text.is_empty() {
        cx.simulate_keystrokes("backspace");
    } else {
        cx.simulate_input(text);
    }
}

/// Whether the thing with this name has the outline of the keyboard: a
/// frame in the colour of text, painted where the thing is. (The window
/// sets a frame on whole device pixels, so the place may differ by a part
/// of a pixel.)
fn outlined(cx: &mut VisualTestContext, selector: &str) -> bool {
    let place = bounds(cx, selector);
    let left = f32::from(place.left());
    let top = f32::from(place.top());
    let colour: Hsla = rgb(TEXT).into();
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window.painted_quads().iter().any(|quad| {
            quad.border_color == colour
                && quad.border_widths.top.0 > 0.
                && (quad.bounds.origin.x.0 / scale - left).abs() < 1.
                && (quad.bounds.origin.y.0 / scale - top).abs() < 1.
        })
    })
}

/// Whether the first thing was painted wholly above the second.
fn above(first: Bounds<Pixels>, second: Bounds<Pixels>) -> bool {
    first.bottom() <= second.top()
}

/// Whether the first thing was painted wholly to the left of the second,
/// in the same row.
fn before(first: Bounds<Pixels>, second: Bounds<Pixels>) -> bool {
    let same_row = first.top() < second.bottom() && second.top() < first.bottom();
    same_row && first.right() <= second.left()
}

fn within(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    inner.top() >= outer.top() && inner.bottom() <= outer.bottom()
}

/// Whether the first thing was painted wholly to the left of the second,
/// in whichever rows the two stand.
fn left_of(first: Bounds<Pixels>, second: Bounds<Pixels>) -> bool {
    first.right() <= second.left()
}

/// Whether the first thing was painted wholly inside the second.
fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    within(inner, outer) && inner.left() >= outer.left() && inner.right() <= outer.right()
}

/// Whether two lengths are the same but for rounding to device pixels.
fn near(a: Pixels, b: Pixels) -> bool {
    (f32::from(a) - f32::from(b)).abs() < 1.
}

/// Everything a state of the vault may show under the band, besides the
/// sentence that says the state and the notes. The first row and its action
/// stand for the list.
const PARTS: [&str; 16] = [
    "vault-intro",
    "vault-master",
    "vault-rule",
    "vault-master-again",
    "vault-set-up",
    "vault-unlock",
    "vault-working",
    "vault-problem",
    "vault-lock",
    "vault-kept",
    "vault-columns",
    "vault-row-0",
    "vault-delete-0",
    "vault-empty",
    "vault-unavailable",
    "vault-delete-yes-0",
];

/// Holds that the page shows these parts and none of the others.
fn assert_shows(cx: &mut VisualTestContext, expected: &[&str]) {
    for part in expected {
        assert!(PARTS.contains(part), "{part} is no part");
    }
    for part in PARTS {
        assert_eq!(shown(cx, part), expected.contains(&part), "{part}");
    }
}

/// The notes in the order they are read.
const NOTES: [&str; 5] = [
    "vault-note-protection",
    "vault-note-master",
    "vault-directory",
    "vault-files",
    "vault-note-delete",
];

/// The largest area a rectangle of the frame colours under the band, in
/// square logical pixels.
///
/// GPUI paints a frame side by side: the same rectangle once for each side,
/// clipped to that side. What a rectangle colours is the part of it that
/// shows, so the hairline at the left of the rail counts as the line it is
/// and not as the rail it goes down.
fn largest_area_under_the_band(cx: &mut VisualTestContext) -> f32 {
    let under = f32::from(bounds(cx, "vault-band").bottom());
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .map(|quad| quad.bounds.intersect(&quad.content_mask.bounds))
            .filter(|shown| shown.origin.y.0 / scale > under - 0.5)
            .map(|shown| {
                let width = (shown.size.width.0 / scale).max(0.);
                let height = (shown.size.height.0 / scale).max(0.);
                width * height
            })
            .fold(0., f32::max)
    })
}

/// Holds that the page has no background under its band. Every large area
/// costs time on each key press when the window is drawn in software: the
/// page has text, frames, fields and lines there, and nothing behind them.
/// No rectangle colours as much as one row of the main part would.
fn assert_no_background(cx: &mut VisualTestContext) {
    let largest = largest_area_under_the_band(cx);
    let limit = MAIN_MAX_WIDTH * ROW_HEIGHT;
    assert!(largest < limit, "a rectangle of {largest} square pixels");
}

// Without a window.

#[test]
fn printing_an_event_shows_nothing_of_the_master_password() {
    let events = [
        VaultPageEvent::SetUpRequested(secret(MASTER)),
        VaultPageEvent::UnlockRequested(secret(MASTER)),
    ];
    for event in &events {
        for printed in [format!("{event:?}"), format!("{event:#?}")] {
            assert!(!printed.contains(MASTER), "{printed}");
            assert!(!printed.contains("not-a-real"), "{printed}");
            assert!(!printed.contains("master-password"), "{printed}");
            // That there is a request is no secret.
            assert!(printed.contains("Requested"), "{printed}");
        }
    }
    assert!(format!("{:?}", events[0]).starts_with("SetUpRequested"));
    assert!(format!("{:?}", events[1]).starts_with("UnlockRequested"));
    // A list of events prints as little: that is how a failed test shows
    // them.
    let printed = format!("{events:?}");
    assert!(!printed.contains(MASTER), "{printed}");

    // What holds no secret is printed as it is.
    assert_eq!(format!("{:?}", VaultPageEvent::Closed), "Closed");
    assert_eq!(
        format!("{:?}", VaultPageEvent::LockRequested),
        "LockRequested"
    );
    let forget = VaultPageEvent::ForgetRequested {
        profile: "p-lab".to_owned(),
        slot: SecretSlot::Jump,
    };
    let printed = format!("{forget:?}");
    assert!(
        printed.contains("p-lab") && printed.contains("Jump"),
        "{printed}"
    );

    // Two requests are the same if they carry the same master password.
    assert_eq!(events[0], VaultPageEvent::SetUpRequested(secret(MASTER)));
    assert_ne!(events[0], VaultPageEvent::SetUpRequested(secret(OTHER)));
    assert_ne!(events[0], events[1]);
}

#[test]
fn the_rule_for_a_master_password_is_the_one_the_core_keeps_to() {
    // The page says the rule before the core is asked: the two numbers are
    // one number.
    assert_eq!(MIN_MASTER, 12);
    assert_eq!(MIN_MASTER, mimir_core::secrets::MIN_MASTER);
    // The words of these tests are what their names say.
    assert!(MASTER.chars().count() >= MIN_MASTER);
    assert!(OTHER.chars().count() >= MIN_MASTER);
    assert!(SHORT.chars().count() < MIN_MASTER);
    assert_ne!(MASTER, OTHER);

    assert_eq!(with_count("vault.master_rule"), "At least 12 characters.");
    assert_eq!(
        with_count("vault.problem_short"),
        "This is too short. A master password needs at least 12 characters."
    );
    assert_eq!(
        mimir_ui::text("vault.master_rule", "de"),
        "Mindestens %{count} Zeichen."
    );
}

#[test]
fn the_state_of_the_vault_is_one_sentence() {
    assert_eq!(
        state_text(Some(VaultStatus::NotSetUp)),
        "There is no vault yet."
    );
    assert_eq!(
        state_text(Some(VaultStatus::Locked)),
        "The vault is locked."
    );
    assert_eq!(
        state_text(Some(VaultStatus::Unlocked)),
        "The vault is open."
    );
    assert_eq!(
        state_text(Some(VaultStatus::Unavailable)),
        "There is no vault in this run."
    );
    // Asked and not answered is none of the four, and is not said to be.
    assert_eq!(state_text(None), "The state of the vault is not known yet.");

    assert_eq!(
        mimir_ui::text("vault.state_locked", "de"),
        "Der Tresor ist verschlossen."
    );
    assert_eq!(
        mimir_ui::text("vault.state_open", "de"),
        "Der Tresor ist offen."
    );
    assert_eq!(
        mimir_ui::text("vault.state_not_set_up", "de"),
        "Es gibt noch keinen Tresor."
    );
}

#[test]
fn a_secret_is_named_by_what_it_logs_in_to() {
    assert_eq!(slot_text(SecretSlot::Login), "Login");
    assert_eq!(slot_text(SecretSlot::Jump), "Jump host");
    assert_eq!(mimir_ui::text("vault.slot_login", "de"), "Anmeldung");
    assert_eq!(mimir_ui::text("vault.slot_jump", "de"), "Sprunghost");
}

#[test]
fn every_text_of_the_page_exists_in_german_and_english() {
    // The keys are read from the code of the page, so that none is
    // forgotten here. A key may stand on the line after the macro's name.
    let path = format!("{}/src/vault_page.rs", env!("CARGO_MANIFEST_DIR"));
    let source = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    let keys: BTreeSet<String> = source
        .split("t!(")
        .skip(1)
        .filter_map(|rest| rest.trim_start().strip_prefix("\"vault."))
        .filter_map(|rest| rest.split_once('"'))
        .map(|(name, _)| format!("vault.{name}"))
        .collect();
    assert!(keys.len() > 35, "the keys of the page were found: {keys:?}");

    for key in &keys {
        for locale in ["de", "en"] {
            let text = mimir_ui::text(key, locale);
            assert!(
                text != *key && !text.is_empty(),
                "{key} is missing in {locale}"
            );
        }
    }

    // Each language has exactly these texts for the page: none is missing
    // in one of them, and none is kept that the page does not use.
    for locale in ["de", "en"] {
        let path = format!("{}/locales/{locale}.yml", env!("CARGO_MANIFEST_DIR"));
        let content =
            std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
        let kept: BTreeSet<String> = content
            .lines()
            .filter_map(|line| line.split_once(": "))
            .map(|(key, _)| key.to_owned())
            .filter(|key| key.starts_with("vault."))
            .collect();
        assert_eq!(kept, keys, "{locale}");
    }

    // The two texts the main window needs to lead here. The key opens the
    // page, not the vault: its words must not read like the action that
    // unlocks.
    assert_eq!(mimir_ui::text("sidebar.vault", "en"), "Vault");
    assert_eq!(mimir_ui::text("sidebar.vault", "de"), "Tresor");
    assert_eq!(
        mimir_ui::text("keys.open_vault", "en"),
        "Open the page Vault"
    );
    assert_eq!(
        mimir_ui::text("keys.open_vault", "de"),
        "Die Seite Tresor öffnen"
    );
    assert_ne!(
        mimir_ui::text("keys.open_vault", "en"),
        mimir_ui::text("vault.unlock", "en")
    );
    assert_ne!(
        mimir_ui::text("keys.open_vault", "de"),
        mimir_ui::text("vault.unlock", "de")
    );
}

#[test]
fn a_row_of_the_list_has_room_on_one_line_in_a_narrow_window_in_both_languages() {
    use mimir_ui::theme::{PAD, SIDEBAR_WIDTH};
    // The narrow window the pages are looked at in, with the sidebar at
    // the width it starts with: what is left for a row of the list.
    let room = 1000. - SIDEBAR_WIDTH - 2. * PAD;
    for locale in ["en", "de"] {
        // The row with its question, which is the widest it gets: the
        // action must not go to a line of its own for want of room.
        let row = vault_page::row_width(locale);
        assert!(row <= room, "{locale}: {row} in {room}");
    }
    // The question is what the room is kept for: it is the wider thing.
    assert!(vault_page::row_width("de") > vault_page::row_width("en"));
}

#[test]
fn the_texts_say_what_the_page_does_in_both_languages() {
    assert_eq!(mimir_ui::text("vault.title", "en"), "Vault");
    assert_eq!(mimir_ui::text("vault.title", "de"), "Tresor");
    // The way back keeps the words it has on every page.
    for locale in ["de", "en"] {
        assert_eq!(
            mimir_ui::text("vault.back", locale),
            mimir_ui::text("audit.back", locale),
            "{locale}"
        );
    }

    // An action says what happens.
    let actions = [
        ("vault.set_up", "Set up the vault", "Tresor einrichten"),
        ("vault.unlock", "Open the vault", "Tresor öffnen"),
        ("vault.lock", "Lock the vault", "Tresor verschließen"),
        ("vault.delete", "Delete", "Löschen"),
        ("vault.keep", "Keep", "Behalten"),
    ];
    for (key, english, german) in actions {
        assert_eq!(mimir_ui::text(key, "en"), english, "{key}");
        assert_eq!(mimir_ui::text(key, "de"), german, "{key}");
    }
    assert_eq!(
        mimir_ui::text("vault.delete_question", "en"),
        "Delete this secret?"
    );
    assert_eq!(
        mimir_ui::text("vault.delete_question", "de"),
        "Dieses Geheimnis löschen?"
    );

    // What is wrong is said in a whole sentence.
    assert_eq!(
        mimir_ui::text("vault.wrong", "en"),
        "This is not the master password of the vault."
    );
    assert_eq!(
        mimir_ui::text("vault.wrong", "de"),
        "Das ist nicht das Master-Passwort des Tresors."
    );
    assert_eq!(
        mimir_ui::text("vault.problem_differ", "en"),
        "The two entries are not the same."
    );
    assert_eq!(
        mimir_ui::text("vault.problem_empty", "en"),
        "Type the master password first."
    );
    // Why the core refused is not passed on: a reason could quote a file.
    assert_eq!(mimir_ui::text("vault.failed", "en"), "That did not work.");

    // The table has names for its columns, and a row for a profile that is
    // gone says so.
    assert_eq!(mimir_ui::text("vault.column_profile", "en"), "Profile");
    assert_eq!(mimir_ui::text("vault.column_profile", "de"), "Profil");
    assert_eq!(mimir_ui::text("vault.column_secret", "en"), "Secret");
    assert_eq!(mimir_ui::text("vault.column_secret", "de"), "Geheimnis");
    assert_eq!(
        mimir_ui::text("vault.profile_gone", "en"),
        "a profile that is gone"
    );
    assert_eq!(
        mimir_ui::text("vault.profile_gone", "de"),
        "ein Profil, das es nicht mehr gibt"
    );

    // German is written for the page, not left as English.
    for key in [
        "vault.intro",
        "vault.unavailable",
        "vault.empty",
        "vault.master",
        "vault.master_again",
        "vault.kept_title",
        "vault.setting_up",
        "vault.unlocking",
        "vault.failed",
        "vault.directory",
        "vault.directory_none",
    ] {
        let english = mimir_ui::text(key, "en");
        let german = mimir_ui::text(key, "de");
        assert!(german != key && !german.is_empty(), "{key} is missing");
        assert_ne!(german, english, "{key}");
    }
}

#[test]
fn the_notes_promise_what_the_vault_does_and_no_more() {
    // How the vault is protected: the three things the core does, by name.
    for locale in ["de", "en"] {
        let protection = mimir_ui::text("vault.note_protection", locale);
        for part in ["Argon2id", "XChaCha20-Poly1305", "SSH"] {
            assert!(protection.contains(part), "{locale}, {part}: {protection}");
        }
    }
    let protection = mimir_ui::text("vault.note_protection", "en");
    for part in [
        "made from your master password",
        "sealed for itself",
        "bound to its profile",
        "only while the vault is open",
    ] {
        assert!(protection.contains(part), "{part}: {protection}");
    }
    let protection = mimir_ui::text("vault.note_protection", "de");
    for part in [
        "aus deinem Master-Passwort",
        "für sich",
        "an sein Profil gebunden",
        "solange der Tresor offen ist",
    ] {
        assert!(protection.contains(part), "{part}: {protection}");
    }

    // The master password: kept nowhere, not to be recovered, and what
    // follows from that.
    let master = mimir_ui::text("vault.note_master", "en");
    for part in [
        "kept nowhere",
        "does not store it",
        "cannot be recovered",
        "If you forget it, the secrets in the vault are lost.",
    ] {
        assert!(master.contains(part), "{part}: {master}");
    }
    let master = mimir_ui::text("vault.note_master", "de");
    for part in [
        "nirgends aufbewahrt",
        "speichert es nicht",
        "lässt sich nicht wiederherstellen",
        "Vergisst du es, sind die Geheimnisse im Tresor verloren.",
    ] {
        assert!(master.contains(part), "{part}: {master}");
    }

    // Deleting needs no open vault, and Mimir cannot take it back.
    let delete = mimir_ui::text("vault.note_delete", "en");
    for part in [
        "while the vault is locked",
        "never the secret",
        "Mimir cannot bring a deleted secret back.",
    ] {
        assert!(delete.contains(part), "{part}: {delete}");
    }
    let delete = mimir_ui::text("vault.note_delete", "de");
    for part in [
        "während der Tresor verschlossen ist",
        "nie das Geheimnis",
        "Ein gelöschtes Geheimnis kann Mimir nicht zurückholen.",
    ] {
        assert!(delete.contains(part), "{part}: {delete}");
    }

    // The notes have short names, in both languages.
    let titles = [
        (
            "vault.note_protection_title",
            "How the vault is protected",
            "Wie der Tresor geschützt ist",
        ),
        (
            "vault.note_master_title",
            "The master password",
            "Das Master-Passwort",
        ),
        ("vault.directory", "Kept in", "Liegt in"),
        (
            "vault.note_delete_title",
            "Deleting a secret",
            "Ein Geheimnis löschen",
        ),
    ];
    for (key, english, german) in titles {
        assert_eq!(mimir_ui::text(key, "en"), english, "{key}");
        assert_eq!(mimir_ui::text(key, "de"), german, "{key}");
    }

    // No note says that a secret is wiped, erased or safe from anyone: the
    // page vouches for what the core does and for nothing beyond it.
    for key in [
        "vault.note_protection",
        "vault.note_master",
        "vault.note_files",
        "vault.note_delete",
    ] {
        let english = mimir_ui::text(key, "en").to_lowercase();
        for word in ["wipe", "erase", "guarantee", "unbreakable", "military"] {
            assert!(!english.contains(word), "{key}, {word}: {english}");
        }
    }
}

// The page as a whole.

#[gpui::test]
fn the_band_holds_the_name_and_what_can_be_done_with_the_vault(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, unlocked());
    let room = bounds(cx, "vault-page");

    // The band is the first thing of the page: as wide as the page, and as
    // high as the header of a pane with a button in it.
    let band = bounds(cx, "vault-band");
    assert_eq!(band.origin, room.origin);
    assert_eq!(band.size.width, room.size.width);
    assert_eq!(band.size.height, px(BAND_HEIGHT));

    // In it stand the name of the page, the action that locks an open
    // vault and, last, the way back to the panes.
    let parts = ["vault-title", "vault-lock", "vault-back"];
    let painted: Vec<Bounds<Pixels>> = parts.iter().map(|part| bounds(cx, part)).collect();
    for (part, name) in painted.iter().zip(parts) {
        assert!(inside(*part, band), "{name}: {part:?} in {band:?}");
    }
    for (pair, names) in painted.windows(2).zip(parts.windows(2)) {
        assert!(before(pair[0], pair[1]), "{names:?}: {pair:?}");
    }
    assert!(painted[0].left() - band.left() <= px(PAD), "{painted:?}");
    assert!(band.right() - painted[2].right() <= px(PAD), "{painted:?}");

    // The main part starts right under the band, and with the state of the
    // vault: no paragraph stands above it.
    let main = bounds(cx, "vault-main");
    assert_eq!(main.top(), band.bottom());
    assert_eq!(main.left(), room.left());
    let state_line = bounds(cx, "vault-state");
    assert!(inside(state_line, main));
    assert!(
        state_line.top() - main.top() <= px(2. * PAD),
        "{state_line:?}"
    );

    // A vault that is not open has nothing to lock: the band holds the way
    // back alone, in every other state.
    for view in [not_set_up(), locked(), unavailable(), VaultView::default()] {
        let status = view.status;
        set(&page, cx, view);
        let band = bounds(cx, "vault-band");
        assert!(!shown(cx, "vault-lock"), "{status:?}");
        assert!(inside(bounds(cx, "vault-title"), band), "{status:?}");
        assert!(inside(bounds(cx, "vault-back"), band), "{status:?}");
        assert_eq!(bounds(cx, "vault-main").top(), band.bottom(), "{status:?}");
    }
}

// What each state shows.

#[gpui::test]
fn without_a_vault_the_page_offers_to_set_one_up_and_nothing_else(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, not_set_up());

    assert_eq!(state(&page, cx), "There is no vault yet.");
    assert_shows(
        cx,
        &[
            "vault-intro",
            "vault-master",
            "vault-rule",
            "vault-master-again",
            "vault-set-up",
        ],
    );

    // From the top: the state, one sentence about what a vault is for, the
    // two fields with the rule between them, and the action.
    let order = [
        "vault-state",
        "vault-intro",
        "vault-master",
        "vault-rule",
        "vault-master-again",
        "vault-set-up",
    ];
    let main = bounds(cx, "vault-main");
    let painted: Vec<Bounds<Pixels>> = order.iter().map(|part| bounds(cx, part)).collect();
    for (pair, names) in painted.windows(2).zip(order.windows(2)) {
        assert!(above(pair[0], pair[1]), "{names:?}: {pair:?}");
    }
    for (part, name) in painted.iter().zip(order) {
        assert!(inside(*part, main), "{name}: {part:?} in {main:?}");
    }
    // The fields stand one under the other, and the action under them
    // where they start.
    let master = bounds(cx, "vault-master");
    let again = bounds(cx, "vault-master-again");
    assert!(near(master.left(), again.left()), "{master:?}, {again:?}");
    assert!(near(master.size.width, again.size.width));
    assert!(near(bounds(cx, "vault-set-up").left(), master.left()));
    // A field is a row of the grid high and does not stretch across the
    // window.
    assert!(near(master.size.height, px(ROW_HEIGHT)), "{master:?}");
    assert!(master.size.width <= px(24. * INDENT), "{master:?}");

    // The fields are empty, and nothing was asked of the owner.
    assert_eq!(typed(&page, cx), [0, 0]);
    assert_eq!(problem(&page, cx), None);
    assert!(lines(&page, cx).is_empty());
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());

    // Whatever the owner hands over as kept: this state has the form and
    // no list. What was handed over is not thrown away.
    set(&page, cx, in_state(VaultStatus::NotSetUp, kept()));
    assert!(lines(&page, cx).is_empty());
    assert!(!shown(cx, "vault-row-0") && !shown(cx, "vault-kept"));
    assert_eq!(view_of(&page, cx).kept.len(), 4);
}

#[gpui::test]
fn a_locked_vault_asks_for_the_master_password_and_lists_what_it_keeps(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, locked());

    assert_eq!(state(&page, cx), "The vault is locked.");
    assert_shows(
        cx,
        &[
            "vault-master",
            "vault-unlock",
            "vault-kept",
            "vault-columns",
            "vault-row-0",
            "vault-delete-0",
        ],
    );

    // One field, and the action that opens the vault right behind it.
    let field = bounds(cx, "vault-master");
    let action = bounds(cx, "vault-unlock");
    assert!(above(bounds(cx, "vault-state"), field));
    assert!(before(field, action), "{field:?}, {action:?}");
    assert!(action.left() - field.right() <= px(2. * PAD), "{action:?}");

    // Under it the list: it can be read while the vault is locked.
    let order = [
        "vault-master",
        "vault-kept",
        "vault-columns",
        "vault-row-0",
        "vault-row-1",
        "vault-row-2",
        "vault-row-3",
    ];
    let main = bounds(cx, "vault-main");
    let painted: Vec<Bounds<Pixels>> = order.iter().map(|part| bounds(cx, part)).collect();
    for (pair, names) in painted.windows(2).zip(order.windows(2)) {
        assert!(above(pair[0], pair[1]), "{names:?}: {pair:?}");
    }
    for (part, name) in painted.iter().zip(order) {
        assert!(inside(*part, main), "{name}: {part:?} in {main:?}");
    }
    assert_eq!(lines(&page, cx).len(), 4);
    assert!(!shown(cx, "vault-row-4"));

    assert_eq!(typed(&page, cx), [0, 0]);
    assert_eq!(problem(&page, cx), None);
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
}

#[gpui::test]
fn an_open_vault_shows_the_list_and_the_action_that_locks_it(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, unlocked());

    assert_eq!(state(&page, cx), "The vault is open.");
    assert_shows(
        cx,
        &[
            "vault-lock",
            "vault-kept",
            "vault-columns",
            "vault-row-0",
            "vault-delete-0",
        ],
    );

    // The list is what the page is about: it starts within the first rows
    // under the band, and nothing to type stands above it.
    let main = bounds(cx, "vault-main");
    let first = bounds(cx, "vault-row-0");
    assert!(above(bounds(cx, "vault-state"), bounds(cx, "vault-kept")));
    assert!(above(bounds(cx, "vault-columns"), first));
    assert!(first.top() - main.top() <= px(5. * ROW_HEIGHT), "{first:?}");
    assert_eq!(lines(&page, cx).len(), 4);

    // The action that locks stands in the band, where it is at hand
    // however far the list is scrolled.
    assert!(inside(bounds(cx, "vault-lock"), bounds(cx, "vault-band")));
    assert_eq!(typed(&page, cx), [0, 0]);
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
}

#[gpui::test]
fn without_a_place_for_a_vault_the_page_says_so_and_has_nothing_to_type(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, unavailable());

    assert_eq!(state(&page, cx), "There is no vault in this run.");
    assert_shows(cx, &["vault-unavailable"]);
    assert_eq!(
        mimir_ui::text("vault.unavailable", "en"),
        "Mimir has no place for a vault in this run. Nothing can be kept in a vault, and nothing \
         can be read from one."
    );

    // The reason stands right under the state, at the top of the main
    // part.
    let main = bounds(cx, "vault-main");
    let reason = bounds(cx, "vault-unavailable");
    assert!(above(bounds(cx, "vault-state"), reason));
    assert!(inside(reason, main));
    assert!(
        reason.top() - main.top() <= px(3. * ROW_HEIGHT),
        "{reason:?}"
    );

    // Whatever the owner hands over: there is no list to show.
    let odd = VaultView {
        kept: kept(),
        ..unavailable()
    };
    set(&page, cx, odd);
    assert_shows(cx, &["vault-unavailable"]);
    assert!(lines(&page, cx).is_empty());

    // The keyboard has the way back and nothing else to stop at.
    cx.focus(&page);
    assert!(outlined(cx, "vault-back"));
    cx.simulate_keystrokes("tab tab shift-tab");
    assert!(outlined(cx, "vault-back"));
    cx.simulate_input("abc");
    assert_eq!(typed(&page, cx), [0, 0]);
    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), [VaultPageEvent::Closed]);

    // What the page says about a vault is beside it as ever.
    for note in ["vault-note-protection", "vault-note-master"] {
        assert!(inside(bounds(cx, note), bounds(cx, "vault-rail")), "{note}");
    }
}

#[gpui::test]
fn while_the_state_is_not_known_the_page_says_so_and_offers_nothing(cx: &mut TestAppContext) {
    // Asked, and no answer yet.
    let (page, cx, events) = open(cx, VaultView::default());

    assert_eq!(state(&page, cx), "The state of the vault is not known yet.");
    assert_shows(cx, &[]);
    let main = bounds(cx, "vault-main");
    let state_line = bounds(cx, "vault-state");
    assert!(inside(state_line, main));
    assert!(state_line.top() - main.top() <= px(2. * PAD));
    assert!(lines(&page, cx).is_empty());

    // Not even with secrets handed over: a list under no state would say
    // more than is known.
    let odd = VaultView {
        kept: kept(),
        ..VaultView::default()
    };
    set(&page, cx, odd);
    assert_shows(cx, &[]);

    cx.focus(&page);
    assert!(outlined(cx, "vault-back"));
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());

    // The answer arrives: the page shows the state it names.
    set(&page, cx, locked());
    assert_eq!(state(&page, cx), "The vault is locked.");
    assert!(shown(cx, "vault-master") && shown(cx, "vault-row-3"));
}

// Setting the vault up.

#[gpui::test]
fn the_rule_is_said_at_the_field_before_anybody_fails_it(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, not_set_up());

    // Nothing was typed and nothing tried: the rule stands under the field
    // it is about, where that field starts, and nothing is said to be
    // wrong.
    let field = bounds(cx, "vault-master");
    let rule = bounds(cx, "vault-rule");
    assert!(above(field, rule), "{field:?}, {rule:?}");
    assert!(near(rule.top(), field.bottom()), "{field:?}, {rule:?}");
    assert!(near(rule.left(), field.left()), "{field:?}, {rule:?}");
    assert!(above(rule, bounds(cx, "vault-master-again")));
    assert_eq!(problem(&page, cx), None);
    assert!(!shown(cx, "vault-problem"));

    // Typing alone makes nothing wrong: not a password that is still
    // short, and not a second field that does not agree yet.
    type_into(cx, "vault-master", SHORT);
    assert_eq!(typed(&page, cx), [SHORT.len(), 0]);
    assert_eq!(problem(&page, cx), None);
    type_into(cx, "vault-master", MASTER);
    type_into(cx, "vault-master-again", OTHER);
    assert_eq!(typed(&page, cx), [MASTER.len(), OTHER.len()]);
    assert_eq!(problem(&page, cx), None);
    assert!(shown(cx, "vault-rule") && !shown(cx, "vault-problem"));
}

#[gpui::test]
fn set_up_does_nothing_and_says_why_while_the_password_is_short_or_the_two_differ(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx, not_set_up());
    let short = with_count("vault.problem_short");
    let differ = mimir_ui::text("vault.problem_differ", "en");

    // With nothing typed.
    click(cx, "vault-set-up");
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    assert_eq!(problem(&page, cx), Some(short.clone()));

    // A password that is too short, typed twice alike: it is the length
    // that is wrong, and that is said at the first field, in the place of
    // the rule.
    type_into(cx, "vault-master", SHORT);
    type_into(cx, "vault-master-again", SHORT);
    click(cx, "vault-set-up");
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    assert_eq!(problem(&page, cx), Some(short.clone()));
    let field = bounds(cx, "vault-master");
    let said = bounds(cx, "vault-problem");
    assert!(above(field, said), "{field:?}, {said:?}");
    assert!(near(said.left(), field.left()), "{field:?}, {said:?}");
    assert!(above(said, bounds(cx, "vault-master-again")));
    assert!(!shown(cx, "vault-rule"), "the problem says the rule");
    // Nothing was taken from the fields.
    assert_eq!(typed(&page, cx), [SHORT.len(), SHORT.len()]);
    // The keyboard is in the field that is to be changed.
    cx.simulate_input("x");
    assert_eq!(typed(&page, cx), [SHORT.len() + 1, SHORT.len()]);

    // One character less than the rule asks for is too short, and as many
    // as it asks for are enough. Characters count, not bytes.
    type_into(cx, "vault-master", "eleven-char");
    assert_eq!(problem(&page, cx), Some(short.clone()));
    type_into(cx, "vault-master", "\u{e4}\u{e4}\u{e4}\u{e4}\u{e4}\u{e4}");
    assert_eq!(typed(&page, cx), [6, SHORT.len()]);
    assert_eq!(problem(&page, cx), Some(short.clone()));

    // Long enough now: what is wrong is that the two differ, and that is
    // said at the second field. The rule is back at the first.
    type_into(cx, "vault-master", MASTER);
    assert_eq!(problem(&page, cx), Some(differ.clone()));
    let again = bounds(cx, "vault-master-again");
    let said = bounds(cx, "vault-problem");
    assert!(above(again, said), "{again:?}, {said:?}");
    assert!(near(said.left(), again.left()), "{again:?}, {said:?}");
    assert!(above(said, bounds(cx, "vault-set-up")));
    assert!(shown(cx, "vault-rule"));

    click(cx, "vault-set-up");
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    assert_eq!(problem(&page, cx), Some(differ.clone()));
    // The keyboard is in the second field, with what it holds selected:
    // typing replaces it.
    cx.simulate_input(OTHER);
    assert_eq!(typed(&page, cx), [MASTER.len(), OTHER.len()]);
    click(cx, "vault-set-up");
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    assert_eq!(problem(&page, cx), Some(differ));

    // Once the two agree nothing is wrong any more, and the action sends
    // the master password: once, and as it was typed.
    type_into(cx, "vault-master-again", MASTER);
    assert_eq!(problem(&page, cx), None);
    assert!(!shown(cx, "vault-problem"));
    click(cx, "vault-set-up");
    assert_eq!(
        *events.borrow(),
        [VaultPageEvent::SetUpRequested(secret(MASTER))]
    );
    assert_eq!(view_of(&page, cx), not_set_up(), "the owner says what is");
}

#[gpui::test]
fn the_fields_are_empty_as_soon_as_the_master_password_is_on_its_way(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, not_set_up());
    type_into(cx, "vault-master", MASTER);
    type_into(cx, "vault-master-again", MASTER);
    assert_eq!(typed(&page, cx), [MASTER.len(), MASTER.len()]);

    click(cx, "vault-set-up");

    assert_eq!(
        *events.borrow(),
        [VaultPageEvent::SetUpRequested(secret(MASTER))]
    );
    // Both fields, at once: not when the owner answers.
    assert_eq!(typed(&page, cx), [0, 0]);
    assert_eq!(problem(&page, cx), None);
    // While the owner has not answered, what goes on stands where the
    // action stood, and there is nothing to press a second time.
    assert!(shown(cx, "vault-working") && !shown(cx, "vault-set-up"));
    assert!(near(
        bounds(cx, "vault-working").left(),
        bounds(cx, "vault-master").left()
    ));
    cx.simulate_keystrokes("enter");
    type_into(cx, "vault-master", MASTER);
    type_into(cx, "vault-master-again", MASTER);
    cx.simulate_keystrokes("enter");
    assert_eq!(events.borrow().len(), 1, "{:?}", events.borrow());

    // The owner answers with the vault as it is now: open. Nothing of what
    // was typed since is left either.
    set(&page, cx, in_state(VaultStatus::Unlocked, Vec::new()));
    assert_eq!(typed(&page, cx), [0, 0]);
    assert_shows(cx, &["vault-lock", "vault-kept", "vault-empty"]);
    assert_eq!(events.borrow().len(), 1);
}

#[gpui::test]
fn enter_in_the_fields_goes_on_and_sets_the_vault_up(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, not_set_up());

    // Enter in the first field goes on to the second while that is empty:
    // nothing is wrong yet, and nothing is said to be.
    type_into(cx, "vault-master", MASTER);
    cx.simulate_keystrokes("enter");
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    assert_eq!(problem(&page, cx), None);
    cx.simulate_input("abc");
    assert_eq!(typed(&page, cx), [MASTER.len(), 3]);

    // Enter in the second field is the action: the two differ.
    cx.simulate_keystrokes("enter");
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    assert_eq!(
        problem(&page, cx),
        Some(mimir_ui::text("vault.problem_differ", "en"))
    );
    cx.simulate_input(MASTER);
    assert_eq!(typed(&page, cx), [MASTER.len(), MASTER.len()]);
    cx.simulate_keystrokes("enter");
    assert_eq!(
        *events.borrow(),
        [VaultPageEvent::SetUpRequested(secret(MASTER))]
    );
    assert_eq!(typed(&page, cx), [0, 0]);

    // A first field that is too short does not go on: Enter says so there.
    set(&page, cx, unavailable());
    set(&page, cx, not_set_up());
    type_into(cx, "vault-master", SHORT);
    cx.simulate_keystrokes("enter");
    assert_eq!(problem(&page, cx), Some(with_count("vault.problem_short")));
    cx.simulate_input("x");
    assert_eq!(typed(&page, cx), [SHORT.len() + 1, 0]);
    assert_eq!(events.borrow().len(), 1);
}

#[gpui::test]
fn a_master_password_is_sent_as_it_was_typed_and_counted_in_characters(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, not_set_up());
    // Twelve characters that are twenty-four bytes.
    let umlauts = "\u{e4}".repeat(MIN_MASTER);

    type_into(cx, "vault-master", &umlauts);
    type_into(cx, "vault-master-again", &umlauts);
    assert_eq!(typed(&page, cx), [MIN_MASTER, MIN_MASTER]);
    click(cx, "vault-set-up");

    assert_eq!(
        *events.borrow(),
        [VaultPageEvent::SetUpRequested(secret(&umlauts))]
    );
    assert_eq!(problem(&page, cx), None);
}

#[gpui::test]
fn what_is_typed_cannot_be_copied_out_of_the_page(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, not_set_up());

    for field in ["vault-master", "vault-master-again"] {
        type_into(cx, field, MASTER);
        cx.simulate_keystrokes("ctrl-a ctrl-c");
        assert_eq!(clipboard(cx), None, "{field}");
        cx.simulate_keystrokes("ctrl-a ctrl-x");
        assert_eq!(clipboard(cx), None, "{field}");
    }
    // Nothing was cut either.
    assert_eq!(typed(&page, cx), [MASTER.len(), MASTER.len()]);

    set(&page, cx, locked());
    type_into(cx, "vault-master", MASTER);
    cx.simulate_keystrokes("ctrl-a ctrl-c ctrl-a ctrl-x");
    assert_eq!(clipboard(cx), None);
    assert_eq!(typed(&page, cx), [MASTER.len(), 0]);
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
}

// Opening the vault.

#[gpui::test]
fn opening_sends_what_was_typed_and_empties_the_field(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, locked());

    // With Enter in the field.
    type_into(cx, "vault-master", MASTER);
    cx.simulate_keystrokes("enter");
    assert_eq!(
        *events.borrow(),
        [VaultPageEvent::UnlockRequested(secret(MASTER))]
    );
    assert_eq!(typed(&page, cx), [0, 0]);
    // Until the owner answers, what goes on stands where the action stood.
    assert!(shown(cx, "vault-working") && !shown(cx, "vault-unlock"));
    assert!(before(
        bounds(cx, "vault-master"),
        bounds(cx, "vault-working")
    ));
    // The page did not open anything itself.
    assert_eq!(view_of(&page, cx), locked());
    assert_eq!(state(&page, cx), "The vault is locked.");

    // The owner answers: the vault is open. The field is gone, and the
    // list is what was kept.
    set(&page, cx, unlocked());
    assert_shows(
        cx,
        &[
            "vault-lock",
            "vault-kept",
            "vault-columns",
            "vault-row-0",
            "vault-delete-0",
        ],
    );
    // The keyboard is not left in a field that is gone, and not on an
    // action that changes something.
    assert!(outlined(cx, "vault-back"));

    // With a click on the action. A master password need not be long to be
    // tried: the rule is for a new one.
    set(&page, cx, locked());
    type_into(cx, "vault-master", SHORT);
    click(cx, "vault-unlock");
    assert_eq!(
        *events.borrow(),
        [
            VaultPageEvent::UnlockRequested(secret(MASTER)),
            VaultPageEvent::UnlockRequested(secret(SHORT)),
        ]
    );
    assert_eq!(typed(&page, cx), [0, 0]);
    assert_eq!(problem(&page, cx), None);
}

#[gpui::test]
fn the_second_click_of_a_double_click_is_no_second_wish(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, locked());
    type_into(cx, "vault-master", MASTER);

    let middle = bounds(cx, "vault-unlock").center();
    double_click_at(cx, middle);

    assert_eq!(
        *events.borrow(),
        [VaultPageEvent::UnlockRequested(secret(MASTER))],
        "once"
    );
    assert_eq!(problem(&page, cx), None);
}

#[gpui::test]
fn an_empty_field_is_not_sent(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, locked());

    click(cx, "vault-unlock");

    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("Type the master password first.")
    );
    let field = bounds(cx, "vault-master");
    let said = bounds(cx, "vault-problem");
    assert!(above(field, said) && near(said.left(), field.left()));
    assert!(shown(cx, "vault-unlock") && !shown(cx, "vault-working"));

    // The keyboard is in the field, and the sentence goes with the first
    // character.
    cx.simulate_input("a");
    assert_eq!(typed(&page, cx), [1, 0]);
    assert_eq!(problem(&page, cx), None);
    assert!(!shown(cx, "vault-problem"));

    // Enter in the empty field says the same.
    cx.simulate_keystrokes("backspace enter");
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("Type the master password first.")
    );
}

#[gpui::test]
fn a_wrong_master_password_is_said_at_the_field_and_the_keyboard_stays_there(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx, locked());
    type_into(cx, "vault-master", OTHER);
    cx.simulate_keystrokes("enter");
    assert_eq!(
        *events.borrow(),
        [VaultPageEvent::UnlockRequested(secret(OTHER))]
    );
    assert_eq!(typed(&page, cx), [0, 0], "the field is emptied");

    refuse(&page, cx, VaultRefusal::Wrong);

    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("This is not the master password of the vault.")
    );
    // It is said at the field: right under it, where it starts, and above
    // the list.
    let field = bounds(cx, "vault-master");
    let said = bounds(cx, "vault-problem");
    assert!(above(field, said), "{field:?}, {said:?}");
    assert!(near(said.left(), field.left()), "{field:?}, {said:?}");
    assert!(above(said, bounds(cx, "vault-kept")));
    assert!(inside(said, bounds(cx, "vault-main")));
    // The vault is as locked as it was, and can be tried again.
    assert_eq!(state(&page, cx), "The vault is locked.");
    assert!(shown(cx, "vault-unlock") && !shown(cx, "vault-working"));
    assert_eq!(lines(&page, cx).len(), 4);
    assert_eq!(typed(&page, cx), [0, 0]);

    // The keyboard stayed in the field. The sentence was about what the
    // field held: it goes when something else is typed.
    cx.simulate_input("abc");
    assert_eq!(typed(&page, cx), [3, 0]);
    assert_eq!(problem(&page, cx), None);
    assert!(!shown(cx, "vault-problem"));

    // After a click on the action the keyboard is in the field as well.
    type_into(cx, "vault-master", OTHER);
    click(cx, "vault-unlock");
    refuse(&page, cx, VaultRefusal::Wrong);
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("This is not the master password of the vault.")
    );
    cx.simulate_input(MASTER);
    assert_eq!(typed(&page, cx), [MASTER.len(), 0]);
    cx.simulate_keystrokes("enter");
    assert_eq!(
        *events.borrow(),
        [
            VaultPageEvent::UnlockRequested(secret(OTHER)),
            VaultPageEvent::UnlockRequested(secret(OTHER)),
            VaultPageEvent::UnlockRequested(secret(MASTER)),
        ]
    );

    // The owner's next word about the vault takes the sentence back.
    refuse(&page, cx, VaultRefusal::Wrong);
    assert!(shown(cx, "vault-problem"));
    set(&page, cx, locked());
    assert_eq!(problem(&page, cx), None);
    assert!(!shown(cx, "vault-problem"));
}

#[gpui::test]
fn what_did_not_work_is_said_under_the_band_and_nothing_more_specific(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, unlocked());
    let band = bounds(cx, "vault-band");

    click(cx, "vault-lock");
    assert_eq!(*events.borrow(), [VaultPageEvent::LockRequested]);
    refuse(&page, cx, VaultRefusal::Failed);

    assert_eq!(problem(&page, cx).as_deref(), Some("That did not work."));
    // It stands right under the band, as wide as the page, and above the
    // main part: wherever that is scrolled to, it is read.
    let said = bounds(cx, "vault-problem");
    let main = bounds(cx, "vault-main");
    assert!(near(said.top(), band.bottom()), "{said:?}, {band:?}");
    assert_eq!(said.size.width, band.size.width);
    assert!(near(main.top(), said.bottom()), "{main:?}, {said:?}");
    assert_eq!(bounds(cx, "vault-band"), band, "the band stays");
    // The page shows the vault as the owner said it is: still open.
    assert_eq!(state(&page, cx), "The vault is open.");
    assert!(shown(cx, "vault-lock"));

    // The owner's next word about the vault takes the sentence back.
    set(&page, cx, unlocked());
    assert_eq!(problem(&page, cx), None);
    assert!(!shown(cx, "vault-problem"));
    assert_eq!(bounds(cx, "vault-main").top(), band.bottom());

    // A request to open that failed for another reason than the master
    // password is not said at the field: the page does not know that what
    // was typed is at fault.
    set(&page, cx, locked());
    type_into(cx, "vault-master", MASTER);
    cx.simulate_keystrokes("enter");
    refuse(&page, cx, VaultRefusal::Failed);
    assert_eq!(problem(&page, cx).as_deref(), Some("That did not work."));
    let said = bounds(cx, "vault-problem");
    assert!(above(said, bounds(cx, "vault-main")), "{said:?}");
    assert!(near(said.top(), band.bottom()));
    // The action is back, and the sentence stays while something is
    // typed: it was not about the field.
    assert!(shown(cx, "vault-unlock") && !shown(cx, "vault-working"));
    cx.simulate_input("abc");
    assert_eq!(typed(&page, cx), [3, 0]);
    assert_eq!(problem(&page, cx).as_deref(), Some("That did not work."));
    // A new request takes it back.
    cx.simulate_keystrokes("enter");
    assert_eq!(problem(&page, cx), None);
    assert_eq!(events.borrow().len(), 3, "{:?}", events.borrow());
}

#[gpui::test]
fn what_was_typed_is_gone_when_the_state_of_the_vault_changes(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, not_set_up());
    type_into(cx, "vault-master", MASTER);
    type_into(cx, "vault-master-again", OTHER);
    click(cx, "vault-set-up");
    assert!(problem(&page, cx).is_some());

    // The same state again, as when the owner looked anew: what is being
    // typed stays, and so does what the page says about it.
    set(&page, cx, not_set_up());
    assert_eq!(typed(&page, cx), [MASTER.len(), OTHER.len()]);
    assert!(problem(&page, cx).is_some());

    // Another state: both fields are empty, also the one that state does
    // not show, and nothing is said to be wrong.
    set(&page, cx, locked());
    assert_eq!(typed(&page, cx), [0, 0]);
    assert_eq!(problem(&page, cx), None);
    assert!(!shown(cx, "vault-problem"));

    type_into(cx, "vault-master", MASTER);
    assert_eq!(typed(&page, cx), [MASTER.len(), 0]);
    // The list changes, the state does not: the field keeps what it holds.
    set(&page, cx, in_state(VaultStatus::Locked, many(2)));
    assert_eq!(typed(&page, cx), [MASTER.len(), 0]);
    assert_eq!(lines(&page, cx).len(), 2);

    for other in [unlocked(), unavailable(), VaultView::default()] {
        set(&page, cx, locked());
        type_into(cx, "vault-master", MASTER);
        assert_eq!(typed(&page, cx), [MASTER.len(), 0]);
        let status = other.status;
        set(&page, cx, other);
        assert_eq!(typed(&page, cx), [0, 0], "{status:?}");
    }
    // Back in a state with a field, the field is empty.
    set(&page, cx, locked());
    assert_eq!(typed(&page, cx), [0, 0]);
    set(&page, cx, not_set_up());
    assert_eq!(typed(&page, cx), [0, 0]);
    assert_eq!(problem(&page, cx), None);

    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
}

// The list.

#[gpui::test]
fn a_row_names_the_profile_and_which_of_its_secrets_is_kept(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, unlocked());

    let rows = lines(&page, cx);
    assert_eq!(
        rows,
        [
            KeptLine {
                profile: "Build server".to_owned(),
                id: None,
                secret: "Login".to_owned(),
                known: true,
                asks_delete: false,
            },
            KeptLine {
                profile: "Lab".to_owned(),
                id: None,
                secret: "Login".to_owned(),
                known: true,
                asks_delete: false,
            },
            KeptLine {
                profile: "Lab".to_owned(),
                id: None,
                secret: "Jump host".to_owned(),
                known: true,
                asks_delete: false,
            },
            // The owner knows no profile of this id: the row says so, and
            // names the id the secret is kept under.
            KeptLine {
                profile: "a profile that is gone".to_owned(),
                id: Some("p-old".to_owned()),
                secret: "Login".to_owned(),
                known: false,
                asks_delete: false,
            },
        ]
    );

    // The table: the names of the columns, and under each its cells. A row
    // ends with its action.
    let names = bounds(cx, "vault-columns");
    let profiles = bounds(cx, "vault-head-profile");
    let secrets = bounds(cx, "vault-head-secret");
    assert!(inside(profiles, names) && inside(secrets, names));
    assert!(before(profiles, secrets));
    for index in 0..4 {
        let row = bounds(cx, &format!("vault-row-{index}"));
        let profile = bounds(cx, &format!("vault-profile-{index}"));
        let secret = bounds(cx, &format!("vault-secret-{index}"));
        let delete = bounds(cx, &format!("vault-delete-{index}"));
        for cell in [profile, secret, delete] {
            assert!(inside(cell, row), "row {index}: {cell:?} in {row:?}");
        }
        assert!(near(profile.left(), profiles.left()), "row {index}");
        assert!(near(secret.left(), secrets.left()), "row {index}");
        assert!(before(profile, secret), "row {index}");
        assert!(before(secret, delete), "row {index}");
        assert!(above(names, row), "row {index}");
    }
    // The rows follow each other without a gap, and a row with one line
    // of text is little higher than a row of the grid.
    let rows: Vec<Bounds<Pixels>> = (0..4)
        .map(|index| bounds(cx, &format!("vault-row-{index}")))
        .collect();
    for pair in rows.windows(2) {
        assert!(near(pair[0].bottom(), pair[1].top()), "{pair:?}");
    }
    assert!(rows[0].size.height < px(1.5 * ROW_HEIGHT), "{rows:?}");
    // The row of the profile that is gone has the id under its words.
    assert!(rows[3].size.height > rows[0].size.height, "{rows:?}");

    // The page shows the rows in the order it is given them.
    let mut turned = kept();
    turned.reverse();
    set(&page, cx, in_state(VaultStatus::Unlocked, turned));
    let rows = lines(&page, cx);
    assert_eq!(rows[0].profile, "a profile that is gone");
    assert_eq!(rows[1].secret, "Jump host");
    assert_eq!(rows[3].profile, "Build server");
}

#[gpui::test]
fn a_name_is_shown_as_given_and_never_cut_short(cx: &mut TestAppContext) {
    let long = "A build server with a name that goes on and on ".repeat(6);
    let rows = vec![
        row("p-long", Some(long.as_str()), SecretSlot::Login),
        // A profile the owner knows, and that has no name to show: the id
        // stands for it, and it is not said to be gone.
        row("p-blank", Some("  "), SecretSlot::Jump),
        row("p-short", Some("Lab"), SecretSlot::Login),
    ];
    let (page, cx, _events) = open(cx, in_state(VaultStatus::Unlocked, rows));

    let shown_rows = lines(&page, cx);
    assert_eq!(shown_rows[0].profile, long);
    assert!(shown_rows[0].known && shown_rows[0].id.is_none());
    assert_eq!(shown_rows[1].profile, "p-blank");
    assert!(shown_rows[1].known && shown_rows[1].id.is_none());

    // The long name takes as many lines as it needs in its cell: the row
    // grows, and the cells beside it stay in their columns.
    let tall = bounds(cx, "vault-row-0");
    let short = bounds(cx, "vault-row-2");
    assert!(tall.size.height > short.size.height, "{tall:?}, {short:?}");
    assert!(inside(tall, bounds(cx, "vault-main")));
    assert!(near(
        bounds(cx, "vault-profile-0").size.width,
        bounds(cx, "vault-profile-2").size.width
    ));
    assert!(near(
        bounds(cx, "vault-secret-0").left(),
        bounds(cx, "vault-secret-2").left()
    ));
    assert!(near(
        bounds(cx, "vault-delete-0").left(),
        bounds(cx, "vault-delete-2").left()
    ));
    assert!(above(tall, bounds(cx, "vault-row-1")));
}

#[gpui::test]
fn an_empty_vault_says_that_nothing_is_kept(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, in_state(VaultStatus::Unlocked, Vec::new()));

    assert_shows(cx, &["vault-lock", "vault-kept", "vault-empty"]);
    assert!(mimir_ui::text("vault.empty", "en").starts_with("Nothing is kept."));
    assert!(mimir_ui::text("vault.empty", "de").starts_with("Nichts wird aufbewahrt."));
    // The sentence stands where the table would: under the name of the
    // list, in the main part.
    let empty = bounds(cx, "vault-empty");
    assert!(above(bounds(cx, "vault-kept"), empty));
    assert!(inside(empty, bounds(cx, "vault-main")));
    assert!(lines(&page, cx).is_empty());

    // A locked vault that keeps nothing says the same under its field.
    set(&page, cx, in_state(VaultStatus::Locked, Vec::new()));
    assert_shows(
        cx,
        &["vault-master", "vault-unlock", "vault-kept", "vault-empty"],
    );
    assert!(above(bounds(cx, "vault-master"), bounds(cx, "vault-empty")));

    // With a secret the sentence is gone.
    set(&page, cx, in_state(VaultStatus::Locked, many(1)));
    assert!(!shown(cx, "vault-empty") && shown(cx, "vault-row-0"));
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
}

// Deleting a secret.

#[gpui::test]
fn delete_asks_in_place_and_only_the_second_step_deletes(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, unlocked());
    let asked_from = bounds(cx, "vault-row-2");

    click(cx, "vault-delete-2");

    assert!(
        events.borrow().is_empty(),
        "the first click only asks: {:?}",
        events.borrow()
    );
    assert_eq!(asking(&page, cx), [false, false, true, false]);
    // The question stands where the action of the row was, in the room
    // the row kept for it: nothing moves.
    let asked = bounds(cx, "vault-row-2");
    assert_eq!(asked, asked_from, "the row is where it was");
    let yes = bounds(cx, "vault-delete-yes-2");
    let no = bounds(cx, "vault-delete-no-2");
    assert!(inside(yes, asked) && inside(no, asked), "{yes:?}, {no:?}");
    assert!(before(yes, no), "{yes:?}, {no:?}");
    assert!(before(bounds(cx, "vault-secret-2"), yes));
    assert!(
        !shown(cx, "vault-delete-2"),
        "it makes room for the question"
    );
    for other in ["vault-delete-0", "vault-delete-1", "vault-delete-3"] {
        assert!(shown(cx, other), "{other} is as it was");
    }

    click(cx, "vault-delete-yes-2");

    // The secret is named by its profile and by which one it is: the jump
    // host of the profile, not its login.
    assert_eq!(
        *events.borrow(),
        [VaultPageEvent::ForgetRequested {
            profile: "p-lab".to_owned(),
            slot: SecretSlot::Jump,
        }]
    );
    assert_eq!(asking(&page, cx), [false; 4], "the question is answered");
    // The row is there until the owner takes it away: the page deletes
    // nothing itself.
    assert_eq!(view_of(&page, cx), unlocked());
    assert!(shown(cx, "vault-row-2") && shown(cx, "vault-delete-2"));

    // The owner answers with what is kept now.
    let mut left = kept();
    left.remove(2);
    set(&page, cx, in_state(VaultStatus::Unlocked, left));
    assert_eq!(lines(&page, cx).len(), 3);
    assert!(!shown(cx, "vault-row-3"));
    assert_eq!(events.borrow().len(), 1);
}

#[gpui::test]
fn keep_takes_the_question_back(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, unlocked());

    click(cx, "vault-delete-0");
    assert_eq!(asking(&page, cx), [true, false, false, false]);
    click(cx, "vault-delete-no-0");

    assert_eq!(asking(&page, cx), [false; 4]);
    assert!(shown(cx, "vault-delete-0") && !shown(cx, "vault-delete-no-0"));
    // The keyboard is back where the question was asked from.
    assert!(outlined(cx, "vault-delete-0"));
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
}

#[gpui::test]
fn the_keyboard_goes_to_the_answer_that_keeps(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, unlocked());

    // Enter twice is no way to delete something.
    click(cx, "vault-delete-1");
    assert!(outlined(cx, "vault-delete-no-1") && !outlined(cx, "vault-delete-yes-1"));
    cx.simulate_keystrokes("enter");
    assert_eq!(asking(&page, cx), [false; 4]);
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());

    // With the keyboard alone: the action asks, Space keeps as Enter does.
    assert!(outlined(cx, "vault-delete-1"));
    cx.simulate_keystrokes("enter");
    assert_eq!(asking(&page, cx), [false, true, false, false]);
    cx.simulate_keystrokes("space");
    assert_eq!(asking(&page, cx), [false; 4]);
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());

    // The other answer is one step back.
    cx.simulate_keystrokes("enter shift-tab");
    assert!(outlined(cx, "vault-delete-yes-1"));
    cx.simulate_keystrokes("enter");
    assert_eq!(
        *events.borrow(),
        [VaultPageEvent::ForgetRequested {
            profile: "p-lab".to_owned(),
            slot: SecretSlot::Login,
        }]
    );
    // The keyboard is on the action of that row, not on an answer that is
    // gone.
    assert!(outlined(cx, "vault-delete-1"));
}

#[gpui::test]
fn moving_on_takes_the_question_back(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, unlocked());

    // With the keyboard.
    click(cx, "vault-delete-0");
    cx.simulate_keystrokes("tab");
    assert_eq!(asking(&page, cx), [false; 4]);
    assert!(shown(cx, "vault-delete-0"));

    // With the pointer, on the action of another row: the question is
    // about that row now.
    click(cx, "vault-delete-0");
    assert_eq!(asking(&page, cx), [true, false, false, false]);
    click(cx, "vault-delete-3");
    assert_eq!(asking(&page, cx), [false, false, false, true]);
    assert!(shown(cx, "vault-delete-0") && !shown(cx, "vault-delete-yes-0"));

    // And on something that is no row.
    click(cx, "vault-lock");
    assert_eq!(asking(&page, cx), [false; 4]);
    assert_eq!(*events.borrow(), [VaultPageEvent::LockRequested]);
}

#[gpui::test]
fn the_question_is_about_a_secret_and_not_about_a_place_in_the_list(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, unlocked());
    click(cx, "vault-delete-1");
    assert_eq!(asking(&page, cx), [false, true, false, false]);

    // The list changes under the question: the secret is first now, and
    // the other secret of its profile is not asked about.
    let mut turned = kept();
    turned.swap(0, 1);
    set(&page, cx, in_state(VaultStatus::Unlocked, turned));

    assert_eq!(asking(&page, cx), [true, false, false, false]);
    click(cx, "vault-delete-yes-0");
    assert_eq!(
        *events.borrow(),
        [VaultPageEvent::ForgetRequested {
            profile: "p-lab".to_owned(),
            slot: SecretSlot::Login,
        }]
    );
}

#[gpui::test]
fn a_question_about_a_secret_that_is_gone_is_gone_with_it(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, unlocked());
    click(cx, "vault-delete-3");
    assert_eq!(asking(&page, cx), [false, false, false, true]);

    let mut left = kept();
    left.remove(3);
    set(&page, cx, in_state(VaultStatus::Unlocked, left));

    assert_eq!(asking(&page, cx), [false; 3]);
    for index in 0..4 {
        assert!(!shown(cx, &format!("vault-delete-yes-{index}")), "{index}");
    }
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    // The keyboard is not left on an answer that is not there.
    assert!(has_keyboard(&page, cx));
    assert!(outlined(cx, "vault-back"));
    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), [VaultPageEvent::Closed]);
}

#[gpui::test]
fn a_secret_can_be_deleted_while_the_vault_is_locked(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, locked());
    type_into(cx, "vault-master", "abc");

    click(cx, "vault-delete-3");
    assert_eq!(asking(&page, cx), [false, false, false, true]);
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    click(cx, "vault-delete-yes-3");

    // No master password was asked for, and none was sent.
    assert_eq!(
        *events.borrow(),
        [VaultPageEvent::ForgetRequested {
            profile: "p-old".to_owned(),
            slot: SecretSlot::Login,
        }]
    );
    assert_eq!(problem(&page, cx), None);
    // What is being typed for the master password is no part of that.
    assert_eq!(typed(&page, cx), [3, 0]);
    assert_eq!(state(&page, cx), "The vault is locked.");
}

#[gpui::test]
fn lock_asks_the_owner_and_changes_nothing_itself(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, unlocked());

    click(cx, "vault-lock");

    assert_eq!(*events.borrow(), [VaultPageEvent::LockRequested]);
    // The vault is as the owner said until it says otherwise.
    assert_eq!(view_of(&page, cx), unlocked());
    assert_eq!(state(&page, cx), "The vault is open.");
    assert!(shown(cx, "vault-lock") && outlined(cx, "vault-lock"));

    // The owner answers: locked. The keyboard is not left on an action
    // that is gone: it is in the field, where the next thing is typed.
    set(&page, cx, locked());
    assert_eq!(state(&page, cx), "The vault is locked.");
    assert!(!shown(cx, "vault-lock"));
    assert!(has_keyboard(&page, cx));
    cx.simulate_input("abc");
    assert_eq!(typed(&page, cx), [3, 0]);
    assert_eq!(events.borrow().len(), 1);
}

// The keyboard alone.

#[gpui::test]
fn tab_walks_the_stops_of_a_new_vault_in_the_order_they_are_read(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, not_set_up());
    for control in ["vault-back", "vault-set-up"] {
        assert!(!outlined(cx, control), "{control} before the keyboard");
    }

    // The keyboard comes to the page and goes on to the field of the
    // master password: typing it is what the page is opened for.
    cx.focus(&page);
    assert!(!outlined(cx, "vault-back") && !outlined(cx, "vault-set-up"));
    cx.simulate_input("a");
    assert_eq!(typed(&page, cx), [1, 0]);

    // The second field, then the action.
    cx.simulate_keystrokes("tab");
    cx.simulate_input("bc");
    assert_eq!(typed(&page, cx), [1, 2]);
    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "vault-set-up") && !outlined(cx, "vault-back"));
    // What is typed now is no text for a field.
    cx.simulate_input("x");
    assert_eq!(typed(&page, cx), [1, 2]);

    // From the last stop Tab goes round to the top of the page, where the
    // band is: the way back, and then the first field again. What a field
    // holds is selected when Tab comes to it: typing replaces it.
    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "vault-back") && !outlined(cx, "vault-set-up"));
    cx.simulate_keystrokes("tab");
    assert!(!outlined(cx, "vault-back"));
    cx.simulate_input("zz");
    assert_eq!(typed(&page, cx), [2, 2]);

    // And back with Shift.
    cx.simulate_keystrokes("shift-tab");
    assert!(outlined(cx, "vault-back"));
    cx.simulate_keystrokes("shift-tab");
    assert!(outlined(cx, "vault-set-up") && !outlined(cx, "vault-back"));
    cx.simulate_keystrokes("shift-tab");
    assert!(!outlined(cx, "vault-set-up"));
    cx.simulate_input("q");
    assert_eq!(typed(&page, cx), [2, 1]);
    cx.simulate_keystrokes("shift-tab");
    cx.simulate_input("r");
    assert_eq!(typed(&page, cx), [1, 1]);

    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
}

#[gpui::test]
fn tab_walks_the_stops_of_a_locked_vault_in_the_order_they_are_read(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, locked());

    // The field first.
    cx.focus(&page);
    cx.simulate_input("abc");
    assert_eq!(typed(&page, cx), [3, 0]);

    // Then the action behind it, the actions of the rows from the top,
    // and round to the way back in the band.
    let stops = [
        "vault-unlock",
        "vault-delete-0",
        "vault-delete-1",
        "vault-delete-2",
        "vault-delete-3",
        "vault-back",
    ];
    for (index, stop) in stops.iter().enumerate() {
        cx.simulate_keystrokes("tab");
        assert!(outlined(cx, stop), "{stop}");
        for (other_index, other) in stops.iter().enumerate() {
            if other_index != index {
                assert!(!outlined(cx, other), "{other} while on {stop}");
            }
        }
    }
    cx.simulate_keystrokes("tab");
    assert!(!outlined(cx, "vault-back"));
    cx.simulate_input("z");
    assert_eq!(typed(&page, cx), [1, 0], "what the field held was selected");

    // And back with Shift, the same way.
    for stop in stops.iter().rev() {
        cx.simulate_keystrokes("shift-tab");
        assert!(outlined(cx, stop), "{stop}");
    }
    cx.simulate_keystrokes("shift-tab");
    assert!(!outlined(cx, "vault-unlock"));
    cx.simulate_input("yy");
    assert_eq!(typed(&page, cx), [2, 0]);

    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    assert_eq!(asking(&page, cx), [false; 4]);
}

#[gpui::test]
fn tab_walks_the_stops_of_an_open_vault_in_the_order_they_are_read(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, unlocked());

    // The keyboard arrives on the way back, and on nothing that changes
    // something: a stray Enter leaves the page and locks or deletes
    // nothing.
    cx.focus(&page);
    assert!(outlined(cx, "vault-back") && !outlined(cx, "vault-lock"));

    // Under the band the actions of the rows, from the top. From the last
    // of them Tab goes round to the band, which is read from the left:
    // the action that locks, then the way back.
    let stops = [
        "vault-delete-0",
        "vault-delete-1",
        "vault-delete-2",
        "vault-delete-3",
        "vault-lock",
        "vault-back",
    ];
    for stop in stops {
        cx.simulate_keystrokes("tab");
        assert!(outlined(cx, stop), "{stop}");
    }
    for stop in stops.iter().rev().skip(1) {
        cx.simulate_keystrokes("shift-tab");
        assert!(outlined(cx, stop), "{stop}");
    }
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());

    // An open question has its two answers in that order, where the
    // action of its row was.
    cx.simulate_keystrokes("enter");
    assert_eq!(asking(&page, cx), [true, false, false, false]);
    assert!(outlined(cx, "vault-delete-no-0"));
    cx.simulate_keystrokes("shift-tab");
    assert!(outlined(cx, "vault-delete-yes-0"));
    cx.simulate_keystrokes("shift-tab");
    assert!(outlined(cx, "vault-back"), "the stop before the rows");
    assert_eq!(asking(&page, cx), [false; 4]);

    // Space presses as Enter does.
    cx.simulate_keystrokes("shift-tab");
    assert!(outlined(cx, "vault-lock"));
    cx.simulate_keystrokes("space");
    assert_eq!(*events.borrow(), [VaultPageEvent::LockRequested]);
}

#[gpui::test]
fn the_keyboard_arrives_in_the_field_or_on_the_way_back(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, locked());

    cx.focus(&page);
    cx.simulate_input("ab");
    assert_eq!(typed(&page, cx), [2, 0]);

    // A click gives the keyboard to what was clicked.
    click(cx, "vault-delete-1");
    click(cx, "vault-delete-no-1");
    assert!(outlined(cx, "vault-delete-1"));

    // When the keyboard comes to the page anew, as when its owner shows it
    // again, it is in the field again, wherever it was before.
    cx.focus(&page);
    assert!(!outlined(cx, "vault-delete-1"));
    cx.simulate_input("c");
    assert_eq!(typed(&page, cx), [3, 0]);

    // A page with nothing to type takes it on the way back.
    set(&page, cx, unlocked());
    assert!(outlined(cx, "vault-back"));
    click(cx, "vault-delete-0");
    cx.focus(&page);
    assert!(outlined(cx, "vault-back") && !outlined(cx, "vault-lock"));
    assert_eq!(asking(&page, cx), [false; 4]);
    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), [VaultPageEvent::Closed]);
}

#[gpui::test]
fn the_keyboard_follows_the_state_while_the_user_has_not_moved_it(cx: &mut TestAppContext) {
    // The page is opened before the core has answered: there is nothing to
    // type, and the keyboard is put on the way back.
    let (page, cx, events) = open(cx, VaultView::default());
    cx.focus(&page);
    assert!(outlined(cx, "vault-back"));

    // The answer: locked. The keyboard goes on into the field, where it
    // would have arrived had the state been known.
    set(&page, cx, locked());
    assert!(!outlined(cx, "vault-back"));
    cx.simulate_input("ab");
    assert_eq!(typed(&page, cx), [2, 0]);

    // The vault is opened and locked again under a user who does not move:
    // the keyboard is on the way back while there is nothing to type, and
    // in the field again afterwards.
    set(&page, cx, unlocked());
    assert!(outlined(cx, "vault-back"));
    set(&page, cx, locked());
    assert!(!outlined(cx, "vault-back"));
    cx.simulate_input("c");
    assert_eq!(typed(&page, cx), [1, 0]);

    // A keyboard the user has moved is theirs to place: put on the way
    // back by hand, it stays there whatever becomes of the vault.
    set(&page, cx, unlocked());
    assert!(outlined(cx, "vault-back"));
    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "vault-delete-0"));
    cx.simulate_keystrokes("shift-tab");
    assert!(outlined(cx, "vault-back"));
    set(&page, cx, locked());
    assert!(outlined(cx, "vault-back"));
    cx.simulate_input("x");
    assert_eq!(typed(&page, cx), [0, 0]);
    set(&page, cx, not_set_up());
    assert!(outlined(cx, "vault-back"));

    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
}

#[gpui::test]
fn escape_leaves_the_page_from_anywhere_and_sends_nothing_else(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, locked());

    // While the keyboard is elsewhere, Escape is not for the page.
    cx.simulate_keystrokes("escape");
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());

    // From the field: once, and what was typed does not stay behind on a
    // page that is left.
    type_into(cx, "vault-master", MASTER);
    cx.simulate_keystrokes("escape");
    assert_eq!(*events.borrow(), [VaultPageEvent::Closed], "once");
    assert_eq!(typed(&page, cx), [0, 0]);

    // From an action.
    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "vault-unlock"));
    cx.simulate_keystrokes("escape");
    assert_eq!(*events.borrow(), closed(2));

    // From an open question: the page is left, and the question is not
    // answered with yes on the way.
    click(cx, "vault-delete-0");
    assert_eq!(asking(&page, cx), [true, false, false, false]);
    cx.simulate_keystrokes("escape");
    assert_eq!(*events.borrow(), closed(3));
    assert_eq!(asking(&page, cx), [false; 4]);

    // From a page that says something is wrong: nothing of that is there
    // when the page is shown again.
    click(cx, "vault-unlock");
    assert!(problem(&page, cx).is_some());
    cx.simulate_keystrokes("escape");
    assert_eq!(*events.borrow(), closed(4));
    assert_eq!(problem(&page, cx), None);

    // From the two fields of a new vault, and from the band of an open
    // one.
    set(&page, cx, not_set_up());
    type_into(cx, "vault-master", MASTER);
    type_into(cx, "vault-master-again", MASTER);
    cx.simulate_keystrokes("escape");
    assert_eq!(*events.borrow(), closed(5));
    assert_eq!(typed(&page, cx), [0, 0]);
    set(&page, cx, unlocked());
    click(cx, "vault-lock");
    cx.simulate_keystrokes("escape");
    assert_eq!(events.borrow().len(), 7);
    assert_eq!(events.borrow()[5], VaultPageEvent::LockRequested);
    assert_eq!(events.borrow()[6], VaultPageEvent::Closed);
}

#[gpui::test]
fn the_way_back_asks_for_the_panes_and_does_not_take_the_keyboard(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, locked());
    assert!(!has_keyboard(&page, cx));

    click(cx, "vault-back");

    assert_eq!(*events.borrow(), [VaultPageEvent::Closed]);
    assert!(
        !has_keyboard(&page, cx),
        "where the keyboard goes is up to the owner"
    );

    // What was typed does not stay behind on a page that is left this way
    // either.
    type_into(cx, "vault-master", MASTER);
    click(cx, "vault-back");
    assert_eq!(*events.borrow(), closed(2));
    assert_eq!(typed(&page, cx), [0, 0]);

    // With the keyboard on it, Space presses it as Enter does.
    cx.simulate_keystrokes("shift-tab");
    assert!(outlined(cx, "vault-back"));
    cx.simulate_keystrokes("space");
    assert_eq!(*events.borrow(), closed(3));
}

// Scrolling.

#[gpui::test]
fn the_band_stays_while_the_main_part_scrolls(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, in_state(VaultStatus::Unlocked, many(40)));
    // Wide enough for the rail, and too low for the list.
    cx.simulate_resize(size(px(WIDE), px(LOW)));
    assert!(shown(cx, "vault-rail"));
    let band = bounds(cx, "vault-band");
    let room = bounds(cx, "vault-main");
    let top = bounds(cx, "vault-state");
    assert!(within(top, room));
    assert!(bounds(cx, "vault-row-39").top() >= room.bottom());

    cx.focus(&page);
    cx.simulate_keystrokes("down");
    let a_few_lines = bounds(cx, "vault-state");
    assert!(a_few_lines.top() < top.top());

    cx.simulate_keystrokes("pagedown");
    let a_page = bounds(cx, "vault-state");
    assert!(a_page.top() < a_few_lines.top());
    assert!(
        a_few_lines.top() - a_page.top() < room.size.height,
        "a page less the rows to read on from"
    );

    // The end of the main part is the last secret.
    cx.simulate_keystrokes("end");
    let last = bounds(cx, "vault-row-39");
    assert!(within(last, room), "{last:?} in {room:?}");
    assert!(bounds(cx, "vault-state").bottom() <= room.top());

    // Only the main part moved: the band and its actions stand where they
    // stood, and the room of the main part is the same.
    assert_eq!(bounds(cx, "vault-band"), band);
    assert_eq!(bounds(cx, "vault-main"), room);
    assert!(inside(bounds(cx, "vault-lock"), band));
    assert!(inside(bounds(cx, "vault-back"), band));

    cx.simulate_keystrokes("pageup up");
    assert!(bounds(cx, "vault-row-39").top() > last.top());
    cx.simulate_keystrokes("home");
    assert_eq!(bounds(cx, "vault-state"), top);
    // Up at the top is no further up.
    cx.simulate_keystrokes("up pageup");
    assert_eq!(bounds(cx, "vault-state"), top);

    // A stop that is out of view is brought into view when the keyboard
    // comes to it: back from the action that locks, round to the last
    // row.
    cx.simulate_keystrokes("shift-tab");
    assert!(outlined(cx, "vault-lock"));
    assert_eq!(
        bounds(cx, "vault-state"),
        top,
        "the band needs none of that"
    );
    cx.simulate_keystrokes("shift-tab");
    let action = bounds(cx, "vault-delete-39");
    assert!(outlined(cx, "vault-delete-39"));
    assert!(within(action, room), "{action:?} in {room:?}");
    assert_eq!(bounds(cx, "vault-band"), band);

    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
}

#[gpui::test]
fn the_keys_do_not_scroll_while_a_field_has_the_keyboard(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, in_state(VaultStatus::Locked, many(40)));
    cx.simulate_resize(size(px(WIDE), px(LOW)));
    let room = bounds(cx, "vault-main");
    let top = bounds(cx, "vault-state");
    let field = bounds(cx, "vault-master");
    assert!(within(field, room));
    assert!(bounds(cx, "vault-row-39").top() >= room.bottom());

    // In the field: nothing moves the page under what is being typed.
    // Home and End move the cursor there.
    cx.focus(&page);
    cx.simulate_input("bc");
    cx.simulate_keystrokes("down pagedown up pageup end home");
    assert_eq!(bounds(cx, "vault-state"), top);
    assert_eq!(bounds(cx, "vault-master"), field);
    cx.simulate_input("a");
    cx.simulate_keystrokes("end");
    cx.simulate_input("d");
    assert_eq!(typed(&page, cx), [4, 0]);

    // One stop further the same keys scroll.
    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "vault-unlock"));
    assert_eq!(bounds(cx, "vault-state"), top);
    cx.simulate_keystrokes("down");
    assert!(bounds(cx, "vault-state").top() < top.top());
    cx.simulate_keystrokes("end");
    assert!(within(bounds(cx, "vault-row-39"), room));

    // Back in the field, the field is in view again, with the state above
    // it.
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(bounds(cx, "vault-master"), field);
    assert_eq!(bounds(cx, "vault-state"), top);

    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
}

// The notes.

#[gpui::test]
fn the_notes_stand_in_the_rail_beside_the_content_in_a_wide_window(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, locked());
    let room = bounds(cx, "vault-page");
    let band = bounds(cx, "vault-band");
    let main = bounds(cx, "vault-main");

    // The main part has the width it has beside the rail, and the rail
    // stands right at its side, from the band down to the end of the page.
    let rail = bounds(cx, "vault-rail");
    assert_eq!(main.size.width, main_width_in(WIDE));
    assert_eq!(rail.top(), band.bottom());
    assert_eq!(rail.bottom(), room.bottom());
    assert_eq!(rail.left(), main.right());
    assert_eq!(rail.size.width, px(RAIL_WIDTH));
    assert!(rail.right() <= room.right(), "{rail:?} in {room:?}");

    // The notes stand in it, in the order they are read.
    let painted: Vec<Bounds<Pixels>> = NOTES.iter().map(|part| bounds(cx, part)).collect();
    for (part, name) in painted.iter().zip(NOTES) {
        assert!(inside(*part, rail), "{name}: {part:?} in {rail:?}");
    }
    for (pair, names) in painted.windows(2).zip(NOTES.windows(2)) {
        assert!(above(pair[0], pair[1]), "{names:?}: {pair:?}");
    }
    assert!(painted[0].top() - rail.top() <= px(2. * PAD), "{painted:?}");

    // The content stands beside them and not under them.
    for part in [
        "vault-state",
        "vault-master",
        "vault-unlock",
        "vault-kept",
        "vault-row-0",
        "vault-row-3",
    ] {
        let part_bounds = bounds(cx, part);
        assert!(inside(part_bounds, main), "{part}: {part_bounds:?}");
        assert!(left_of(part_bounds, rail), "{part}: {part_bounds:?}");
    }
    assert!(bounds(cx, "vault-row-0").top() < painted[NOTES.len() - 1].top());

    // They are there in every state of the vault.
    for view in [not_set_up(), unlocked(), VaultView::default()] {
        let status = view.status;
        set(&page, cx, view);
        let rail = bounds(cx, "vault-rail");
        for note in [
            "vault-note-protection",
            "vault-note-master",
            "vault-note-delete",
        ] {
            assert!(inside(bounds(cx, note), rail), "{status:?}: {note}");
        }
    }

    // From the width on that the pages share, the rail is there; one pixel
    // less, and it is not. The main part keeps to its measure.
    for width in [WIDE_FROM, WIDE, 2. * WIDE] {
        cx.simulate_resize(size(px(width), px(TALL)));
        let main = bounds(cx, "vault-main");
        let rail = bounds(cx, "vault-rail");
        assert_eq!(main.size.width, main_width_in(width), "{width}");
        assert_eq!(rail.left(), main.right(), "{width}");
        assert_eq!(bounds(cx, "vault-band").size.width, px(width), "{width}");
    }
    cx.simulate_resize(size(px(WIDE_FROM - 1.), px(TALL)));
    assert!(!shown(cx, "vault-rail"));
}

#[gpui::test]
fn the_notes_follow_the_content_in_a_narrow_window(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, locked());
    make_narrow(cx);
    let room = bounds(cx, "vault-page");
    let main = bounds(cx, "vault-main");

    // There is no rail: the main part has the window to itself.
    assert!(!shown(cx, "vault-rail"));
    assert_eq!(main.left(), room.left());
    assert_eq!(main.size.width, main_width_in(NARROW));

    // Nothing is lost: the same notes stand under the list, in the same
    // order, as the last parts of the main part.
    let order = [
        &["vault-master", "vault-row-0", "vault-row-3"][..],
        &NOTES[..],
    ]
    .concat();
    let painted: Vec<Bounds<Pixels>> = order.iter().map(|part| bounds(cx, part)).collect();
    for (pair, names) in painted.windows(2).zip(order.windows(2)) {
        assert!(above(pair[0], pair[1]), "{names:?}: {pair:?}");
    }
    for (part, name) in painted.iter().zip(&order) {
        assert!(inside(*part, main), "{name}: {part:?} in {main:?}");
    }
    // A sentence keeps to a measure that can be read, whatever the width
    // of the window: 64 cells, about 70 characters of prose.
    for part in [
        "vault-note-protection",
        "vault-note-master",
        "vault-note-delete",
    ] {
        let part_bounds = bounds(cx, part);
        assert!(
            part_bounds.size.width <= px(32. * INDENT),
            "{part}: {part_bounds:?}"
        );
    }

    // The band and the content are as in a wide window: a row is one row,
    // with its action behind it.
    let band = bounds(cx, "vault-band");
    assert_eq!(band.size.width, room.size.width);
    assert!(inside(bounds(cx, "vault-back"), band));
    assert!(before(
        bounds(cx, "vault-master"),
        bounds(cx, "vault-unlock")
    ));
    for index in 0..3 {
        let secret = bounds(cx, &format!("vault-secret-{index}"));
        let delete = bounds(cx, &format!("vault-delete-{index}"));
        assert!(before(secret, delete), "row {index}");
    }
    // A question has room in its row there as well: nothing moves.
    let asked_from = bounds(cx, "vault-row-1");
    click(cx, "vault-delete-1");
    assert_eq!(bounds(cx, "vault-row-1"), asked_from);
    assert!(inside(bounds(cx, "vault-delete-no-1"), asked_from));
    click(cx, "vault-delete-no-1");

    // In every state the notes come last.
    set(&page, cx, not_set_up());
    assert!(above(
        bounds(cx, "vault-set-up"),
        bounds(cx, "vault-note-protection")
    ));
    set(&page, cx, in_state(VaultStatus::Unlocked, Vec::new()));
    assert!(above(
        bounds(cx, "vault-empty"),
        bounds(cx, "vault-note-protection")
    ));
    set(&page, cx, unavailable());
    assert!(above(
        bounds(cx, "vault-unavailable"),
        bounds(cx, "vault-note-protection")
    ));
    assert!(inside(
        bounds(cx, "vault-note-delete"),
        bounds(cx, "vault-main")
    ));
}

#[gpui::test]
fn in_a_narrow_window_the_keys_scroll_on_to_the_notes_under_the_list(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, in_state(VaultStatus::Unlocked, many(40)));
    cx.simulate_resize(size(px(NARROW), px(LOW)));
    let room = bounds(cx, "vault-main");
    let top = bounds(cx, "vault-state");
    assert!(within(top, room));
    assert!(bounds(cx, "vault-note-protection").top() >= room.bottom());

    // The end of the main part is the last of the notes.
    cx.focus(&page);
    cx.simulate_keystrokes("end");
    let last = bounds(cx, "vault-note-delete");
    assert!(within(last, room), "{last:?} in {room:?}");
    assert!(bounds(cx, "vault-row-39").bottom() <= room.top());

    cx.simulate_keystrokes("home");
    assert_eq!(bounds(cx, "vault-state"), top);
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
}

#[gpui::test]
fn the_directory_is_shown_as_given_and_never_cut_short(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, locked());

    assert_eq!(view_of(&page, cx).directory, Some(PathBuf::from(DIRECTORY)));
    // It stands among the notes, above what the files there are.
    let short = bounds(cx, "vault-directory");
    assert!(inside(short, bounds(cx, "vault-rail")));
    assert!(above(short, bounds(cx, "vault-files")));

    // A long path takes more lines and is not cut short.
    let long = PathBuf::from(format!("/home/someone/{}/vault", "deep/".repeat(40)));
    set(
        &page,
        cx,
        VaultView {
            directory: Some(long.clone()),
            ..locked()
        },
    );
    assert_eq!(view_of(&page, cx).directory, Some(long.clone()));
    let tall = bounds(cx, "vault-directory");
    assert!(tall.size.height > short.size.height);
    assert!(inside(tall, bounds(cx, "vault-rail")));
    assert!(above(tall, bounds(cx, "vault-files")));

    // A run without a place for a vault has no directory, and the note
    // says so. Nothing is said about files that are not there.
    set(&page, cx, unavailable());
    assert_eq!(view_of(&page, cx).directory, None);
    assert!(shown(cx, "vault-directory") && !shown(cx, "vault-files"));
    assert_eq!(
        mimir_ui::text("vault.directory_none", "en"),
        "nowhere in this run"
    );

    // In a narrow window the path is under the list, and a long one takes
    // more lines there as well.
    set(&page, cx, locked());
    make_narrow(cx);
    let short = bounds(cx, "vault-directory");
    assert!(above(bounds(cx, "vault-row-3"), short));
    set(
        &page,
        cx,
        VaultView {
            directory: Some(long),
            ..locked()
        },
    );
    assert!(bounds(cx, "vault-directory").size.height > short.size.height);
}

#[gpui::test]
fn the_page_paints_no_large_area(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, locked());
    // The band is filled, and it is as high as a row and a little.
    assert_eq!(bounds(cx, "vault-band").size.height, px(BAND_HEIGHT));

    // Under it nothing is: not behind the field and the list, and not
    // behind the notes in the rail, whose hairline is a line and no more.
    assert!(shown(cx, "vault-rail"));
    assert_no_background(cx);

    // Neither with the keyboard in the field, nor with something typed
    // and selected, nor while a sentence says what is wrong.
    cx.focus(&page);
    assert_no_background(cx);
    type_into(cx, "vault-master", MASTER);
    cx.simulate_keystrokes("ctrl-a");
    assert_no_background(cx);
    cx.simulate_keystrokes("enter");
    refuse(&page, cx, VaultRefusal::Wrong);
    assert!(shown(cx, "vault-problem"));
    assert_no_background(cx);
    refuse(&page, cx, VaultRefusal::Failed);
    assert!(shown(cx, "vault-problem"));
    assert_no_background(cx);

    // Nor while a row asks.
    click(cx, "vault-delete-0");
    assert!(shown(cx, "vault-delete-no-0"));
    assert_no_background(cx);

    // Nor in the other states.
    for view in [
        not_set_up(),
        unlocked(),
        in_state(VaultStatus::Unlocked, Vec::new()),
        unavailable(),
        VaultView::default(),
    ] {
        let status = view.status;
        set(&page, cx, view);
        let largest = largest_area_under_the_band(cx);
        assert!(
            largest < MAIN_MAX_WIDTH * ROW_HEIGHT,
            "{status:?}: a rectangle of {largest} square pixels"
        );
    }

    // Nor in a narrow window, where the notes follow the content.
    set(&page, cx, not_set_up());
    make_narrow(cx);
    assert!(!shown(cx, "vault-rail"));
    assert_no_background(cx);
    click(cx, "vault-set-up");
    assert!(shown(cx, "vault-problem"));
    assert_no_background(cx);
    set(&page, cx, unlocked());
    assert_no_background(cx);
}
