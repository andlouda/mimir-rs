//! The page "Vault": what it shows in each state of the vault, how a master
//! password leaves it, how a kept secret is deleted, and how the ways into
//! the vault are shown and managed: opening with a hardware key, adding one,
//! removing a way, changing the master password, deleting the vault.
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
use mimir_proto::{
    ErrorCode, KeyHeld, KeyRefusal, KeySends, KeyStatus, SecretSlot, SecretText, VaultProof,
    VaultStatus, VaultWay, VaultWayKind,
};
use mimir_ui::page::{BAND_HEIGHT, MAIN_MAX_WIDTH, RAIL_WIDTH, WIDE_FROM};
use mimir_ui::theme::{INDENT, PAD, ROW_HEIGHT, SIDEBAR_WIDTH, TEXT};
use mimir_ui::vault_page::{
    self, action_width, export_text, held_text, loses_text, refused_text, slot_text, state_text,
    tries_text, way_kind_text, ImportHolds, KeptKey, KeptLine, KeptRow, KeyLine, KnownProfile,
    Typed, VaultPage, VaultPageEvent, VaultRefusal, VaultView, WayLine, LABEL_COLUMN, MIN_MASTER,
};

type Events = Rc<RefCell<Vec<VaultPageEvent>>>;

/// Words that are plainly no master password of anyone.
const MASTER: &str = "not-a-real-master-password";
/// Long enough as well, and another one.
const OTHER: &str = "not-the-same-as-the-first";
/// Fewer characters than a master password needs.
const SHORT: &str = "too-short";
/// What the page says where it has no words of its own for what failed.
const FAILED: &str = "That did not work. The bar at the bottom of the window says why. This page \
                      shows what holds now; look, then try again.";
/// Digits that are plainly no PIN of anyone's key.
const PIN: &str = "not-a-real-pin";
/// What the vault of these tests is called: what has to be typed out to
/// delete it.
const VAULT: &str = "vault";
/// The ids the core gave the ways into the vault of these tests. The page
/// never shows them.
const MASTER_WAY: &str = "w-master";
const DESK: &str = "w-key-desk";
const SPARE: &str = "w-key-spare";
/// A key that is plugged in and has all its tries: Mimir sends it a PIN.
const READY: KeyStatus = KeyStatus::Ready {
    tries: 8,
    sends: KeySends::Freely,
};
/// A key with few tries left: Mimir sends it a PIN only with an extra yes.
const FEW: KeyStatus = KeyStatus::Ready {
    tries: 4,
    sends: KeySends::AfterYes,
};

const DIRECTORY: &str = "/home/someone/.local/share/mimir-rs/vault";

/// The widths of the windows of these tests. Neither is a number of its
/// own: they follow from the width from which the pages show their rail.
///
/// A wide window: the notes stand in the rail beside the content.
const WIDE: f32 = WIDE_FROM + 286.;
/// A narrow window: no rail, the notes follow the content.
const NARROW: f32 = WIDE_FROM - 414.;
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
        hop: None,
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

/// A vault in this state whose ways the core has not named: the page as it
/// was before it showed ways.
fn in_state(status: VaultStatus, kept: Vec<KeptRow>) -> VaultView {
    VaultView {
        status: Some(status),
        kept,
        directory: Some(PathBuf::from(DIRECTORY)),
        ..VaultView::default()
    }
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

/// The same view with these ways into the vault, and with what the key
/// that is plugged in says.
fn with_ways(view: VaultView, ways: Vec<VaultWay>, key: Option<KeyStatus>) -> VaultView {
    VaultView {
        name: VAULT.to_owned(),
        ways,
        key,
        ..view
    }
}

/// A locked vault with four secrets and these ways in.
fn locked_with(ways: Vec<VaultWay>, key: Option<KeyStatus>) -> VaultView {
    with_ways(locked(), ways, key)
}

/// An open vault with four secrets and these ways in.
fn open_with(ways: Vec<VaultWay>, key: Option<KeyStatus>) -> VaultView {
    with_ways(unlocked(), ways, key)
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
        ..VaultView::default()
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
    // As once the owner has said that the vault may be opened.
    open_knowing(cx, view, Some(PROTECTED))
}

/// The same, with what the page knows at its first frame of whether the vault
/// may be opened in this run.
fn open_knowing(
    cx: &mut TestAppContext,
    view: VaultView,
    memory: Option<VaultMemory>,
) -> (Entity<VaultPage>, &mut VisualTestContext, Events) {
    cx.update(vault_page::init);
    let (page, cx) = cx.add_window_view(|_window, cx| VaultPage::new(view, memory, cx));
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

/// How many characters each field of the page holds, shown or not.
fn typed_all(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> Typed {
    page.read_with(cx, |page, cx| page.typed_all(cx))
}

/// The rows of the list of ways as the page shows them.
fn way_lines(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> Vec<WayLine> {
    page.read_with(cx, |page, _| page.way_lines())
}

/// What the page says about the key that is plugged in, sentence by
/// sentence.
fn key_says(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> Vec<String> {
    page.read_with(cx, |page, _| page.key_says())
}

/// Whether the extra yes for an attempt with few tries left is chosen.
fn says_yes(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> bool {
    page.read_with(cx, |page, _| page.says_yes())
}

/// What the page says was done last, if it says so.
fn done(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> Option<String> {
    page.read_with(cx, |page, _| page.done())
}

/// Does what the owner does when the core has answered what the key that
/// is plugged in says: the same view, with that answer in it.
fn key_answers(page: &Entity<VaultPage>, cx: &mut VisualTestContext, status: KeyStatus) {
    let view = VaultView {
        key: Some(status),
        ..view_of(page, cx)
    };
    set(page, cx, view);
}

/// Does what the owner does when the core says that a PIN goes to the
/// key now: the key waits to be touched.
fn key_waits(page: &Entity<VaultPage>, cx: &mut VisualTestContext) {
    page.update(cx, |page, cx| page.key_waits(cx));
}

/// What the page says about touching the key while a request is at it:
/// which touch of how many, if there are several, and what to do.
fn touch_says(
    page: &Entity<VaultPage>,
    cx: &mut VisualTestContext,
) -> Option<(Option<String>, String)> {
    page.read_with(cx, |page, _| {
        page.touch_says().map(|line| (line.count, line.says))
    })
}

/// The page asked this many times what the key says, and for nothing else.
fn asked_the_key(times: usize) -> Vec<VaultPageEvent> {
    vec![VaultPageEvent::KeyStatusRequested; times]
}

/// A text of the page with a number in the place of its count.
fn counted(key: &str, count: u32) -> String {
    mimir_ui::text(key, "en").replace("%{count}", &count.to_string())
}

/// Holds that these things stand one under the other in this order, each
/// wholly above the next.
fn assert_in_order(cx: &mut VisualTestContext, order: &[&str]) {
    let painted: Vec<Bounds<Pixels>> = order.iter().map(|part| bounds(cx, part)).collect();
    for (pair, names) in painted.windows(2).zip(order.windows(2)) {
        assert!(above(pair[0], pair[1]), "{names:?}: {pair:?}");
    }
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
const PARTS: [&str; 36] = [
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
    // A vault that existed and is not found.
    "vault-missing",
    "vault-missing-about",
    "vault-gone",
    "vault-delete-yes-0",
    // The ways into the vault and what can be done with them. A vault
    // whose ways the core has not named shows none of these.
    "vault-ways",
    "vault-ways-columns",
    "vault-way-0",
    "vault-change-password",
    "vault-way-open-1",
    "vault-way-remove-0",
    "vault-add-key",
    "vault-keys-unavailable",
    "vault-delete-section",
    "vault-delete-vault",
    "vault-done",
    // The forms.
    "vault-form-key-unlock",
    "vault-form-add-key",
    "vault-form-remove",
    "vault-form-change",
    "vault-form-delete",
    "vault-cancel",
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
const NOTES: [&str; 7] = [
    "vault-note-protection",
    "vault-note-master",
    "vault-note-ways",
    "vault-note-keys",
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
    assert_eq!(
        state_text(Some(VaultStatus::Missing)),
        "The vault is missing."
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
    // The whole page, in whatever files it is: its own and every part below
    // the directory of its name (finding TQ-5: only `vault_page.rs` was read, so
    // a text used in a part of the page was not looked for). To see it
    // fail: use a key in a part of the page that only one language has.
    let source = mimir_testkit::sources::module_code("mimir-ui", "vault_page");
    // And the texts the features of this build choose between: no `t!` with
    // the key itself stands there.
    let by_feature = mimir_testkit::sources::module_code("mimir-ui", "build_features")
        .replace("\"vault.", "t!(\"vault.");
    let source = source + &by_feature;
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
    assert_eq!(mimir_ui::text("vault.failed", "en"), FAILED);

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
        "holds that key only sealed",
        "cannot be recovered",
        "If you forget it, the secrets in the vault are lost.",
    ] {
        assert!(master.contains(part), "{part}: {master}");
    }
    let master = mimir_ui::text("vault.note_master", "de");
    for part in [
        "nirgends aufbewahrt",
        "nur versiegelt im Tresor",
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

/// A vault existed here and is not found (finding H5): the page says so
/// in one clear sentence, offers the one action that says it is gone, and
/// neither a set-up nor anything to type. On the old code there was no such
/// state: the core said "not set up" for a vault moved away, and the page
/// offered a fresh set-up over it.
#[gpui::test]
fn a_missing_vault_is_asked_after_and_no_set_up_is_offered(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, in_state(VaultStatus::Missing, Vec::new()));

    assert_eq!(state(&page, cx), "The vault is missing.");
    assert_shows(cx, &["vault-missing", "vault-missing-about", "vault-gone"]);
    assert_eq!(
        mimir_ui::text("vault.missing", "en"),
        "A vault existed here and is not found. Put it back, or confirm that it is gone."
    );
    assert_eq!(
        mimir_ui::text("vault.missing", "de"),
        "Hier gab es einen Tresor, und er ist nicht zu finden. Lege ihn zurück, oder bestätige, \
         dass er weg ist."
    );
    assert_eq!(mimir_ui::text("vault.gone", "de"), "Der Tresor ist weg");
    assert_eq!(mimir_ui::text("vault.gone", "en"), "The vault is gone");
    // The question stands right under the state.
    assert!(above(
        bounds(cx, "vault-state"),
        bounds(cx, "vault-missing")
    ));
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());

    // The user's word, and nothing else.
    click(cx, "vault-gone");
    assert!(
        matches!(events.borrow().as_slice(), [VaultPageEvent::GoneConfirmed]),
        "{:?}",
        events.borrow()
    );

    // In every other state there is no such word.
    for view in [not_set_up(), locked(), unlocked(), unavailable()] {
        let status = view.status;
        set(&page, cx, view);
        assert!(!shown(cx, "vault-gone"), "{status:?}");
        assert!(!shown(cx, "vault-missing"), "{status:?}");
    }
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

    assert_eq!(problem(&page, cx).as_deref(), Some(FAILED));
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
    assert_eq!(problem(&page, cx).as_deref(), Some(FAILED));
    let said = bounds(cx, "vault-problem");
    assert!(above(said, bounds(cx, "vault-main")), "{said:?}");
    assert!(near(said.top(), band.bottom()));
    // The action is back, and the sentence stays while something is
    // typed: it was not about the field.
    assert!(shown(cx, "vault-unlock") && !shown(cx, "vault-working"));
    cx.simulate_input("abc");
    assert_eq!(typed(&page, cx), [3, 0]);
    assert_eq!(problem(&page, cx).as_deref(), Some(FAILED));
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
    // No secret of a profile and no key; Mimir's own are there all the same.
    assert!(mimir_ui::text("vault.empty", "en").starts_with("No password, no passphrase"));
    assert!(mimir_ui::text("vault.empty", "de").starts_with("Kein Passwort, keine Passphrase"));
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
    // stands at the right edge of the page (since 31 December 2026; before,
    // it followed the main part at once), from the band down to the end of
    // the page.
    let rail = bounds(cx, "vault-rail");
    assert_eq!(main.size.width, main_width_in(WIDE));
    assert_eq!(rail.top(), band.bottom());
    assert_eq!(rail.bottom(), room.bottom());
    assert!(rail.left() >= main.right(), "{rail:?} beside {main:?}");
    assert_eq!(rail.size.width, px(RAIL_WIDTH));
    assert_eq!(rail.right(), room.right(), "{rail:?} in {room:?}");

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
        // The rail ends where the page ends, however wide the window is.
        assert!(rail.left() >= main.right(), "{width}: {rail:?}");
        assert_eq!(rail.right(), px(width), "{width}: {rail:?}");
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

// The ways into the vault, and what can be done with them. Without a
// window first.

/// What Mimir can say when it did not send a PIN, each with its text.
const HELD: [(KeyHeld, &str); 5] = [
    (KeyHeld::TriesUnknown, "vault.held_tries_unknown"),
    (KeyHeld::Reserve, "vault.held_reserve"),
    (KeyHeld::RunLimit, "vault.held_run_limit"),
    (KeyHeld::NotAPin, "vault.held_not_a_pin"),
    (KeyHeld::Unconfirmed, "vault.held_unconfirmed"),
];

/// What a key can say when it refuses, each with its text.
const REFUSED: [(KeyRefusal, &str); 7] = [
    (KeyRefusal::NoKey, "vault.refused_no_key"),
    (KeyRefusal::WrongPin, "vault.refused_wrong_pin"),
    (KeyRefusal::NeedsReplug, "vault.refused_needs_replug"),
    (KeyRefusal::Locked, "vault.refused_locked"),
    (KeyRefusal::NotTouched, "vault.refused_not_touched"),
    (KeyRefusal::NotSupported, "vault.refused_not_supported"),
    (KeyRefusal::Other, "vault.refused_other"),
];

#[test]
fn printing_an_event_shows_no_pin_no_password_and_nothing_typed_for_a_proof() {
    let by_master = VaultProof::Master {
        master: secret(MASTER),
    };
    let by_key = VaultProof::Key {
        way: DESK.to_owned(),
        pin: secret(PIN),
        confirmed: true,
    };
    let events = [
        VaultPageEvent::UnlockWithKeyRequested {
            way: DESK.to_owned(),
            pin: secret(PIN),
            confirmed: false,
        },
        VaultPageEvent::AddKeyRequested {
            proof: by_master.clone(),
            name: "Desk key".to_owned(),
            pin: secret(PIN),
            confirmed: true,
        },
        VaultPageEvent::AddKeyRequested {
            proof: by_key.clone(),
            name: "Spare key".to_owned(),
            pin: secret(PIN),
            confirmed: false,
        },
        VaultPageEvent::RemoveWayRequested {
            proof: by_master.clone(),
            way: DESK.to_owned(),
        },
        VaultPageEvent::RemoveWayRequested {
            proof: by_key.clone(),
            way: SPARE.to_owned(),
        },
        VaultPageEvent::ChangePasswordRequested {
            old: secret(MASTER),
            new: secret(OTHER),
        },
        VaultPageEvent::DeleteVaultRequested {
            proof: by_master,
            name: VAULT.to_owned(),
        },
        VaultPageEvent::DeleteVaultRequested {
            proof: by_key,
            name: VAULT.to_owned(),
        },
        VaultPageEvent::ProveForNewKeyRequested {
            way: DESK.to_owned(),
            pin: secret(PIN),
            confirmed: true,
        },
        VaultPageEvent::SetMasterByKeyRequested {
            way: DESK.to_owned(),
            pin: secret(PIN),
            confirmed: false,
            new: secret(OTHER),
        },
        VaultPageEvent::KeepOnlyRequested {
            proof: VaultProof::Master {
                master: secret(MASTER),
            },
            drop: vec![SPARE.to_owned()],
            new: Some(secret(OTHER)),
        },
        VaultPageEvent::AddKeyRequested {
            proof: VaultProof::Before {},
            name: "Third key".to_owned(),
            pin: secret(PIN),
            confirmed: false,
        },
    ];
    for event in &events {
        for printed in [format!("{event:?}"), format!("{event:#?}")] {
            for typed in [MASTER, OTHER, PIN, "not-a-real", "not-the-same", "-pin"] {
                assert!(!printed.contains(typed), "{typed} in {printed}");
            }
            // That there is a request is no secret.
            assert!(printed.contains("Requested"), "{printed}");
        }
    }
    // A list of events prints as little: that is how a failed test shows
    // them.
    let printed = format!("{events:?}");
    for typed in [MASTER, OTHER, PIN] {
        assert!(!printed.contains(typed), "{typed} in {printed}");
    }

    // What is no secret is printed: which way, what the key is to be
    // called, whether the extra yes was given, and by which way the proof
    // is made.
    let printed = format!("{:?}", events[0]);
    assert!(printed.starts_with("UnlockWithKeyRequested"), "{printed}");
    assert!(
        printed.contains(DESK) && printed.contains("confirmed: false"),
        "{printed}"
    );
    let printed = format!("{:?}", events[1]);
    assert!(
        printed.contains("Desk key") && printed.contains("confirmed: true"),
        "{printed}"
    );
    assert!(printed.contains("Master"), "{printed}");
    let printed = format!("{:?}", events[4]);
    assert!(
        printed.contains(SPARE) && printed.contains(DESK),
        "{printed}"
    );
    let printed = format!("{:?}", events[6]);
    assert!(
        printed.starts_with("DeleteVaultRequested") && printed.contains(VAULT),
        "{printed}"
    );
    assert_eq!(
        format!("{:?}", VaultPageEvent::KeyStatusRequested),
        "KeyStatusRequested"
    );

    // Two requests are the same if they carry the same things.
    assert_eq!(
        events[5],
        VaultPageEvent::ChangePasswordRequested {
            old: secret(MASTER),
            new: secret(OTHER),
        }
    );
    assert_ne!(
        events[5],
        VaultPageEvent::ChangePasswordRequested {
            old: secret(MASTER),
            new: secret(MASTER),
        }
    );
    assert_ne!(events[1], events[2]);
}

#[test]
fn what_the_core_refused_is_told_by_what_was_asked_of_it() {
    let proof = || VaultProof::Master {
        master: secret(MASTER),
    };
    let set_up = VaultPageEvent::SetUpRequested(secret(MASTER));
    let unlock = VaultPageEvent::UnlockRequested(secret(MASTER));
    let with_key = VaultPageEvent::UnlockWithKeyRequested {
        way: DESK.to_owned(),
        pin: secret(PIN),
        confirmed: false,
    };
    let add = VaultPageEvent::AddKeyRequested {
        proof: proof(),
        name: "Desk key".to_owned(),
        pin: secret(PIN),
        confirmed: false,
    };
    let remove = VaultPageEvent::RemoveWayRequested {
        proof: proof(),
        way: DESK.to_owned(),
    };
    let change = VaultPageEvent::ChangePasswordRequested {
        old: secret(MASTER),
        new: secret(OTHER),
    };
    let delete = VaultPageEvent::DeleteVaultRequested {
        proof: proof(),
        name: VAULT.to_owned(),
    };
    let all = [
        &set_up,
        &unlock,
        &with_key,
        &add,
        &remove,
        &change,
        &delete,
        &VaultPageEvent::LockRequested,
        &VaultPageEvent::KeyStatusRequested,
    ];

    // "This secret is wrong" is about the master password where that was
    // typed for itself, about the key where a key was to open the vault,
    // and about the proof where a way in was asked for once more.
    let wrong = |event: &VaultPageEvent| event.refusals().of(ErrorCode::WrongSecret);
    assert_eq!(wrong(&unlock), VaultRefusal::Wrong);
    assert_eq!(wrong(&change), VaultRefusal::Wrong);
    assert_eq!(wrong(&with_key), VaultRefusal::NotThisKey);
    for event in [&add, &remove, &delete] {
        assert_eq!(wrong(event), VaultRefusal::WrongProof, "{event:?}");
    }

    // "The request itself is wrong" is the name of the key where one was
    // to be added and the name of the vault where it was to be deleted.
    // Elsewhere the page is told no more than that it did not work.
    let invalid = |event: &VaultPageEvent| event.refusals().of(ErrorCode::Invalid);
    assert_eq!(invalid(&add), VaultRefusal::NameRefused);
    assert_eq!(invalid(&delete), VaultRefusal::WrongName);
    for event in [&set_up, &unlock, &with_key, &remove, &change] {
        assert_eq!(invalid(event), VaultRefusal::Failed, "{event:?}");
    }

    // The rest means the same whatever was asked.
    for event in all {
        let refusals = event.refusals();
        assert_eq!(
            refusals.of(ErrorCode::TooFewWays),
            VaultRefusal::TooFewWays,
            "{event:?}"
        );
        assert_eq!(
            refusals.of(ErrorCode::Busy),
            VaultRefusal::Busy,
            "{event:?}"
        );
        for code in [
            ErrorCode::Locked,
            ErrorCode::Unavailable,
            ErrorCode::Stopped,
            ErrorCode::UnknownPane,
        ] {
            assert_eq!(
                refusals.of(code),
                VaultRefusal::Failed,
                "{event:?}, {code:?}"
            );
        }
    }
}

#[test]
fn each_thing_the_key_can_say_has_its_own_words_in_both_languages() {
    let keys: Vec<&str> = HELD
        .iter()
        .map(|(_, key)| *key)
        .chain(REFUSED.iter().map(|(_, key)| *key))
        .collect();
    for locale in ["en", "de"] {
        let texts: BTreeSet<String> = keys.iter().map(|key| mimir_ui::text(key, locale)).collect();
        assert_eq!(texts.len(), keys.len(), "{locale}: two say the same");
        for key in &keys {
            let text = mimir_ui::text(key, locale);
            assert!(!text.is_empty() && text != *key, "{locale}: {key}");
        }
    }
    // The page says them as the files have them.
    for (why, key) in HELD {
        assert_eq!(held_text(why), mimir_ui::text(key, "en"), "{why:?}");
    }
    for (why, key) in REFUSED {
        assert_eq!(refused_text(why), mimir_ui::text(key, "en"), "{why:?}");
    }

    // Where Mimir held a PIN back, the words say that nothing is lost.
    for (_, key) in HELD {
        assert!(
            mimir_ui::text(key, "en").ends_with("No try is gone."),
            "{key}"
        );
        assert!(
            mimir_ui::text(key, "de").ends_with("Kein Versuch ist verbraucht."),
            "{key}"
        );
    }
    assert_eq!(
        refused_text(KeyRefusal::WrongPin),
        "The key says that this PIN is wrong."
    );
    assert_eq!(
        mimir_ui::text("vault.refused_wrong_pin", "de"),
        "Der Schlüssel sagt, dass diese PIN falsch ist."
    );
    assert_eq!(
        refused_text(KeyRefusal::NotTouched),
        "The key was not touched in time."
    );

    // The tries that are left are said with a number, or said to be
    // unknown: never left out as if nothing had been asked.
    assert_eq!(tries_text(Some(7)), "Tries left on the key: 7.");
    assert_eq!(tries_text(Some(0)), "Tries left on the key: 0.");
    assert_eq!(
        tries_text(None),
        "How many tries are left on the key could not be read."
    );
    assert_eq!(
        mimir_ui::text("vault.tries_left", "de"),
        "Versuche übrig auf dem Schlüssel: %{count}."
    );
}

#[test]
fn the_texts_of_the_ways_say_what_happens_in_both_languages() {
    assert_eq!(
        way_kind_text(VaultWayKind::MasterPassword),
        "Master password"
    );
    assert_eq!(way_kind_text(VaultWayKind::HardwareKey), "Hardware key");
    assert_eq!(mimir_ui::text("vault.way_key", "de"), "Hardware-Schlüssel");

    // An action says what happens, and keeps its name through its form.
    let actions = [
        ("vault.ways_title", "Ways in", "Zugänge"),
        (
            "vault.way_open",
            "Open with this key",
            "Mit diesem Schlüssel öffnen",
        ),
        ("vault.way_change", "Change", "Ändern"),
        ("vault.way_remove", "Remove", "Entfernen"),
        (
            "vault.add_key",
            "Add a hardware key",
            "Hardware-Schlüssel hinzufügen",
        ),
        (
            "vault.add_this_key",
            "Add this key",
            "Diesen Schlüssel hinzufügen",
        ),
        (
            "vault.form_change",
            "Change the master password",
            "Master-Passwort ändern",
        ),
        (
            "vault.remove_yes",
            "Remove this way in",
            "Diesen Zugang entfernen",
        ),
        ("vault.delete_vault", "Delete the vault", "Tresor löschen"),
        (
            "vault.delete_vault_yes",
            "Delete the vault for good",
            "Tresor endgültig löschen",
        ),
        ("vault.delete_vault_no", "Keep the vault", "Tresor behalten"),
        ("vault.cancel", "Cancel", "Abbrechen"),
        ("vault.key_look", "Look again", "Noch einmal nachsehen"),
        (
            "vault.touch",
            "Touch the key now.",
            "Berühre jetzt den Schlüssel.",
        ),
        (
            "vault.touch_soon",
            "Touch the key as soon as it blinks.",
            "Berühre den Schlüssel, sobald er blinkt.",
        ),
        (
            "vault.touch_again",
            "Touch the key once more: it blinks again.",
            "Berühre den Schlüssel noch einmal: Er blinkt wieder.",
        ),
    ];
    for (key, english, german) in actions {
        assert_eq!(mimir_ui::text(key, "en"), english, "{key}");
        assert_eq!(mimir_ui::text(key, "de"), german, "{key}");
    }

    // The page says "hardware key", and says once what else such a key is
    // called: in the note about them, and nowhere else.
    for locale in ["en", "de"] {
        let note = mimir_ui::text("vault.note_keys", locale);
        assert!(note.contains("FIDO2"), "{locale}: {note}");
        assert!(
            note.contains("Passkey") || note.contains("passkey"),
            "{note}"
        );
        let path = format!("{}/locales/{locale}.yml", env!("CARGO_MANIFEST_DIR"));
        let content =
            std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
        let named: Vec<&str> = content
            .lines()
            .filter(|line| line.starts_with("vault."))
            .filter(|line| line.contains("FIDO") || line.to_lowercase().contains("passkey"))
            .collect();
        assert_eq!(named.len(), 1, "{locale}: {named:?}");
    }

    // Why a way in is asked for once more, in one sentence.
    let why = mimir_ui::text("vault.why_proof", "en");
    assert!(
        why.contains("once more") && why.contains("nobody watches"),
        "{why}"
    );
    assert_eq!(why.matches(". ").count(), 0, "one sentence: {why}");
    // Two touches, said before the first, and why.
    let touches = mimir_ui::text("vault.two_touches", "en");
    for part in ["twice", "make it known to the vault", "ask it"] {
        assert!(touches.contains(part), "{part}: {touches}");
    }
    let touches = mimir_ui::text("vault.two_touches", "de");
    for part in ["zweimal", "bekannt zu machen", "zu fragen"] {
        assert!(touches.contains(part), "{part}: {touches}");
    }
    // At the reserve: why nothing is sent, how the count comes back, and
    // that the vault still opens another way.
    let back = mimir_ui::text("vault.reserve_back", "en");
    for part in ["right PIN", "once", "maker's tool", "browser"] {
        assert!(back.contains(part), "{part}: {back}");
    }
    let back = mimir_ui::text("vault.reserve_back", "de");
    for part in [
        "richtige PIN",
        "einmal",
        "Werkzeug des Herstellers",
        "Browser",
    ] {
        assert!(back.contains(part), "{part}: {back}");
    }
    assert_eq!(
        mimir_ui::text("vault.other_way", "en"),
        "The master password is another way in."
    );
    // What is needed where too few ways would be left.
    let few = mimir_ui::text("vault.too_few_ways", "en");
    assert!(
        few.contains("a master password, or at least two hardware keys")
            && few.contains("different devices"),
        "{few}"
    );
    let few = mimir_ui::text("vault.too_few_ways", "de");
    assert!(
        few.contains("ein Master-Passwort oder mindestens zwei Hardware-Schlüssel")
            && few.contains("verschiedene Geräte"),
        "{few}"
    );

    // How many secrets are lost with the vault, and that they do not come
    // back.
    assert_eq!(
        loses_text(4, &[]),
        "Deleting the vault loses what it keeps: 4 passwords and passphrases of profiles, \
         the seals, the sealed record of the agents, and every way into it. None of it comes back."
    );
    assert!(loses_text(1, &[]).contains(": 1 password or passphrase of a profile,"));
    assert!(loses_text(0, &[]).contains("keeps no password"));
    for count in [1, 4] {
        assert!(loses_text(count, &[]).contains("comes back"), "{count}");
    }
    assert!(loses_text(0, &[]).contains("not come back"));
    // Without a way in the vault cannot be deleted here, and can be
    // removed by hand.
    let by_hand = mimir_ui::text("vault.delete_by_hand", "en");
    for part in ["no way into the vault", "cannot delete it", "by hand"] {
        assert!(by_hand.contains(part), "{part}: {by_hand}");
    }
    let by_hand = mimir_ui::text("vault.delete_by_hand", "de");
    for part in ["keinen Zugang", "nicht löschen", "von Hand"] {
        assert!(by_hand.contains(part), "{part}: {by_hand}");
    }
}

#[test]
fn nothing_of_the_ways_is_wider_than_the_page_in_either_window_or_language() {
    // What is left for the main part where the pages are looked at: in the
    // small window beside the sidebar, and in the large one beside the
    // sidebar and the rail.
    let small = 1000. - SIDEBAR_WIDTH;
    let large = (1700. - SIDEBAR_WIDTH - RAIL_WIDTH).min(MAIN_MAX_WIDTH);
    for main in [small, large] {
        let room = main - 2. * PAD;
        for locale in ["en", "de"] {
            // A way with its actions stands on one line.
            let row = vault_page::way_row_width(locale);
            assert!(row <= room, "{locale}: a way of {row} in {room}");
            // No name of a field is wider than its column.
            for key in [
                "vault.master",
                "vault.master_again",
                "vault.old",
                "vault.new",
                "vault.key_name",
                "vault.pin",
                "vault.pin_new",
                "vault.proof_with",
                "vault.proof_pin",
                "vault.label_way",
                "vault.tries",
                "vault.delete_name",
            ] {
                let cells = mimir_ui::text(key, locale).chars().count() as f32;
                assert!(
                    cells * INDENT / 2. <= LABEL_COLUMN,
                    "{locale}: {key} is {cells} cells"
                );
            }
            // An action does not wrap: each has room behind the names of
            // the fields, and the two answers of a form have it together.
            let fields = room - LABEL_COLUMN - PAD;
            let width = |key: &str| action_width(&mimir_ui::text(key, locale));
            for key in [
                "vault.unlock",
                "vault.add_key",
                "vault.add_this_key",
                "vault.form_change",
                "vault.key_look",
                "vault.delete_vault",
                "vault.way_open",
            ] {
                assert!(width(key) <= fields, "{locale}: {key}");
            }
            for (yes, no) in [
                ("vault.remove_yes", "vault.keep"),
                ("vault.delete_vault_yes", "vault.delete_vault_no"),
                ("vault.add_this_key", "vault.cancel"),
                ("vault.form_change", "vault.cancel"),
                ("vault.unlock", "vault.cancel"),
            ] {
                let both = width(yes) + width(no) + PAD;
                assert!(
                    both <= fields,
                    "{locale}: {yes} and {no}: {both} in {fields}"
                );
            }
        }
    }
}

// The list of ways.

#[gpui::test]
fn the_ways_in_are_listed_for_a_locked_and_for_an_open_vault(cx: &mut TestAppContext) {
    let ways = vec![master_way(), desk_key(), spare_key()];
    let (page, cx, events) = open(cx, locked_with(ways.clone(), Some(READY)));

    // The master password, then each hardware key with the name the user
    // gave it.
    let expected = [
        WayLine {
            kind: "Master password".to_owned(),
            name: String::new(),
        },
        WayLine {
            kind: "Hardware key".to_owned(),
            name: "Desk key".to_owned(),
        },
        WayLine {
            kind: "Hardware key".to_owned(),
            name: "Spare key".to_owned(),
        },
    ];
    assert_eq!(way_lines(&page, cx), expected);
    // No id and nothing a way is made of.
    for line in way_lines(&page, cx) {
        for id in [MASTER_WAY, DESK, SPARE] {
            assert!(
                !line.kind.contains(id) && !line.name.contains(id),
                "{line:?}"
            );
        }
    }

    // The list stands under the field of the master password and above
    // what is kept: who can get in, then what is inside.
    assert_in_order(
        cx,
        &[
            "vault-state",
            "vault-master",
            "vault-ways",
            "vault-ways-columns",
            "vault-way-0",
            "vault-way-1",
            "vault-way-2",
            "vault-kept",
            "vault-row-0",
        ],
    );
    assert!(!shown(cx, "vault-way-3"));
    // A table: the names of the columns, and each cell under its name.
    let main = bounds(cx, "vault-main");
    let kinds = bounds(cx, "vault-head-kind");
    let names = bounds(cx, "vault-head-name");
    assert!(before(kinds, names));
    for index in 0..3 {
        let row = bounds(cx, &format!("vault-way-{index}"));
        let kind = bounds(cx, &format!("vault-way-kind-{index}"));
        let name = bounds(cx, &format!("vault-way-name-{index}"));
        assert!(inside(row, main), "row {index}: {row:?}");
        assert!(inside(kind, row) && inside(name, row), "row {index}");
        assert!(near(kind.left(), kinds.left()), "row {index}");
        assert!(near(name.left(), names.left()), "row {index}");
        assert!(before(kind, name), "row {index}");
    }
    // The action of a row stands behind its cells.
    assert!(before(
        bounds(cx, "vault-way-name-1"),
        bounds(cx, "vault-way-open-1")
    ));
    assert!(inside(
        bounds(cx, "vault-way-open-1"),
        bounds(cx, "vault-way-1")
    ));

    // The same list while the vault is open, from the first rows on.
    set(&page, cx, open_with(ways, Some(READY)));
    assert_eq!(way_lines(&page, cx), expected);
    assert_in_order(
        cx,
        &[
            "vault-state",
            "vault-ways",
            "vault-way-0",
            "vault-way-2",
            "vault-add-key",
            "vault-kept",
            "vault-row-0",
            "vault-row-3",
            "vault-delete-section",
            "vault-delete-vault",
        ],
    );
    let first = bounds(cx, "vault-way-0");
    assert!(first.top() - main.top() <= px(5. * ROW_HEIGHT), "{first:?}");

    // A name is shown as given and never cut short: it takes more lines
    // in its cell.
    let long = "A key with a name that goes on and on ".repeat(3);
    let named = vec![master_way(), key_way(DESK, &long), spare_key()];
    set(&page, cx, open_with(named, Some(READY)));
    assert_eq!(way_lines(&page, cx)[1].name, long);
    let tall = bounds(cx, "vault-way-1");
    assert!(tall.size.height > bounds(cx, "vault-way-2").size.height);
    assert!(inside(tall, bounds(cx, "vault-main")));
    // A name is data: a character that does not show is written as its
    // code, so that no name can hide a part of itself.
    let odd = vec![master_way(), key_way(DESK, "Desk\u{7}key")];
    set(&page, cx, open_with(odd, Some(READY)));
    let shown_name = way_lines(&page, cx)[1].name.clone();
    assert!(!shown_name.contains('\u{7}'), "{shown_name:?}");
    assert!(shown_name.starts_with("Desk") && shown_name.ends_with("key"));

    // Without a vault, and while its state is not known, there is no list.
    for view in [not_set_up(), unavailable(), VaultView::default()] {
        let status = view.status;
        set(
            &page,
            cx,
            with_ways(view, vec![master_way(), desk_key()], Some(READY)),
        );
        assert!(way_lines(&page, cx).is_empty(), "{status:?}");
        assert!(!shown(cx, "vault-ways") && !shown(cx, "vault-way-0"));
    }
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
}

/// Everything that opens a form of the ways, and the line that says why
/// some of it is missing.
const OFFERS: [&str; 8] = [
    "vault-change-password",
    "vault-way-open-0",
    "vault-way-open-1",
    "vault-way-remove-0",
    "vault-way-remove-1",
    "vault-add-key",
    "vault-delete-vault",
    "vault-keys-unavailable",
];

#[gpui::test]
fn each_action_is_there_exactly_when_it_can_be_used(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, VaultView::default());
    let master = || vec![master_way()];
    let both = || vec![master_way(), desk_key()];
    let keys = || vec![desk_key(), spare_key()];
    let unavailable_keys = Some(KeyStatus::Unavailable);

    let cases: Vec<(&str, VaultView, Vec<&str>)> = vec![
        // No vault: nothing to manage.
        (
            "not set up",
            with_ways(not_set_up(), master(), Some(READY)),
            vec![],
        ),
        // Locked: a way cannot be added or removed. The master password
        // can be changed, and the vault can be deleted.
        (
            "locked, a master password",
            locked_with(master(), Some(READY)),
            vec!["vault-change-password", "vault-delete-vault"],
        ),
        // A hardware key that is a way in opens a locked vault.
        (
            "locked, a master password and a key",
            locked_with(both(), Some(READY)),
            vec![
                "vault-change-password",
                "vault-way-open-1",
                "vault-delete-vault",
            ],
        ),
        // Until the key has said how it stands, nothing is offered that
        // may not be there.
        (
            "locked, the key has not answered",
            locked_with(both(), None),
            vec!["vault-change-password", "vault-delete-vault"],
        ),
        // A run that cannot talk to hardware keys: no action for them, and
        // one line says so.
        (
            "locked, no hardware keys in this run",
            locked_with(both(), unavailable_keys),
            vec![
                "vault-change-password",
                "vault-delete-vault",
                "vault-keys-unavailable",
            ],
        ),
        (
            "locked, keys only",
            locked_with(keys(), Some(READY)),
            vec!["vault-way-open-0", "vault-way-open-1", "vault-delete-vault"],
        ),
        // Open: ways are added and removed here, but only a way whose
        // removal leaves enough: a master password, or two other ways.
        // The only way in is never offered for removal.
        (
            "open, a master password",
            open_with(master(), Some(READY)),
            vec![
                "vault-change-password",
                "vault-add-key",
                "vault-delete-vault",
            ],
        ),
        // Without the master password one key would be left: no.
        // Without the key the master password is left: yes.
        (
            "open, a master password and a key",
            open_with(both(), Some(READY)),
            vec![
                "vault-change-password",
                "vault-way-remove-1",
                "vault-add-key",
                "vault-delete-vault",
            ],
        ),
        // No key is plugged in: it can be plugged in once the form asks.
        (
            "open, no key plugged in",
            open_with(both(), Some(KeyStatus::NoKey)),
            vec![
                "vault-change-password",
                "vault-way-remove-1",
                "vault-add-key",
                "vault-delete-vault",
            ],
        ),
        // With two keys beside it, the master password can go as well.
        (
            "open, a master password and two keys",
            open_with(vec![master_way(), desk_key(), spare_key()], Some(READY)),
            vec![
                "vault-change-password",
                "vault-way-remove-0",
                "vault-way-remove-1",
                "vault-add-key",
                "vault-delete-vault",
            ],
        ),
        // Without a master password there is none to change, and a key
        // proves what is asked for once more. Of two keys neither can go:
        // one key alone would be left.
        (
            "open, keys only",
            open_with(keys(), Some(READY)),
            vec!["vault-add-key", "vault-delete-vault"],
        ),
        // What needs no hardware key stays while this run cannot talk to
        // them.
        (
            "open, no hardware keys in this run",
            open_with(both(), unavailable_keys),
            vec![
                "vault-change-password",
                "vault-way-remove-1",
                "vault-delete-vault",
                "vault-keys-unavailable",
            ],
        ),
        // Nothing can be proved without a key where keys are the only
        // ways: nothing is offered that could not be finished.
        (
            "open, keys only, no hardware keys in this run",
            open_with(keys(), unavailable_keys),
            vec!["vault-keys-unavailable"],
        ),
        // A vault whose ways the core has not named offers none of this.
        ("open, ways not known", unlocked(), vec![]),
        ("locked, ways not known", locked(), vec![]),
        ("no vault in this run", unavailable(), vec![]),
    ];
    for (name, view, expected) in cases {
        // From a state that is not known, so that no case follows from
        // the one before it.
        set(&page, cx, VaultView::default());
        set(&page, cx, view);
        for part in &expected {
            assert!(OFFERS.contains(part), "{part} is no offer");
        }
        for part in OFFERS {
            assert_eq!(shown(cx, part), expected.contains(&part), "{name}: {part}");
        }
        // No form is open by itself.
        for form in [
            "vault-form-key-unlock",
            "vault-form-add-key",
            "vault-form-remove",
            "vault-form-change",
            "vault-form-delete",
        ] {
            assert!(!shown(cx, form), "{name}: {form}");
        }
    }

    // Where the vault cannot be deleted here, the page still says where it
    // is and that it can be removed by hand.
    set(&page, cx, VaultView::default());
    set(&page, cx, open_with(keys(), unavailable_keys));
    assert!(shown(cx, "vault-delete-section") && shown(cx, "vault-delete-by-hand"));
    assert_eq!(
        mimir_ui::text("vault.keys_unavailable", "en"),
        "This run of Mimir cannot talk to hardware keys: none can open the vault here, and none \
         can be added."
    );
}

#[gpui::test]
fn the_page_asks_what_the_key_says_once_where_a_key_could_do_something(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, VaultView::default());

    // A locked vault with a master password alone: a key has nothing to
    // do there, and none is asked.
    set(&page, cx, locked_with(vec![master_way()], None));
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());

    // An open vault: a key could be added. The page asks, once.
    set(&page, cx, open_with(vec![master_way()], None));
    assert_eq!(*events.borrow(), asked_the_key(1));
    assert!(!shown(cx, "vault-add-key"), "not before the answer");
    // The owner looks anew and has no answer yet: not asked again.
    set(&page, cx, open_with(vec![master_way()], None));
    assert_eq!(*events.borrow(), asked_the_key(1));

    // The answer: the action for a key is there.
    key_answers(&page, cx, READY);
    assert!(shown(cx, "vault-add-key"));
    assert_eq!(view_of(&page, cx).key, Some(READY));
    assert_eq!(*events.borrow(), asked_the_key(1));

    // Another state in which a key could do something, and nothing known
    // of the key: asked again. A state that comes with the answer asks
    // nothing.
    set(&page, cx, locked_with(vec![master_way(), desk_key()], None));
    assert_eq!(*events.borrow(), asked_the_key(2));
    key_answers(&page, cx, READY);
    set(
        &page,
        cx,
        open_with(vec![master_way(), desk_key()], Some(READY)),
    );
    assert_eq!(*events.borrow(), asked_the_key(2));
}

#[gpui::test]
fn what_the_key_says_about_itself_is_no_answer_to_a_request(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, VaultView::default());
    set(&page, cx, locked_with(vec![master_way(), desk_key()], None));
    assert_eq!(*events.borrow(), asked_the_key(1));

    // The master password is on its way before the key has answered.
    type_into(cx, "vault-master", MASTER);
    cx.simulate_keystrokes("enter");
    assert_eq!(events.borrow().len(), 2);
    assert!(shown(cx, "vault-working") && !shown(cx, "vault-unlock"));

    // The key answers. The vault has not: there is still nothing to press
    // a second time.
    key_answers(&page, cx, READY);
    assert!(shown(cx, "vault-working") && !shown(cx, "vault-unlock"));
    assert_eq!(state(&page, cx), "The vault is locked.");

    // The vault answers.
    set(
        &page,
        cx,
        open_with(vec![master_way(), desk_key()], Some(READY)),
    );
    assert_eq!(state(&page, cx), "The vault is open.");
    assert!(!shown(cx, "vault-working"));
    assert_eq!(events.borrow().len(), 2);
}

// Which touch the key waits for, and what becomes of a PIN.

/// Opens the form that adds a key on an open vault with a master password
/// and sends it filled in.
fn send_a_new_key(page: &Entity<VaultPage>, cx: &mut VisualTestContext) {
    click(cx, "vault-add-key");
    key_answers(page, cx, READY);
    type_into(cx, "vault-key-name", "Desk key");
    type_into(cx, "vault-proof-master", MASTER);
    type_into(cx, "vault-pin", PIN);
    click(cx, "vault-add-this-key");
}

#[gpui::test]
fn while_a_key_is_added_the_page_says_which_of_its_touches_the_key_waits_for(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx, open_with(vec![master_way()], Some(READY)));
    // Nothing is at the key: the page says nothing about touching it, and
    // a word of the core that belongs to no request of the page counts
    // for none.
    assert_eq!(touch_says(&page, cx), None);
    key_waits(&page, cx);
    assert_eq!(touch_says(&page, cx), None);

    send_a_new_key(&page, cx);
    assert!(matches!(
        events.borrow().last(),
        Some(VaultPageEvent::AddKeyRequested { .. })
    ));
    // The request has left, and the way in is checked first: the key does
    // not blink yet, and the page does not say that it does.
    let soon = "Touch the key as soon as it blinks.".to_owned();
    assert_eq!(touch_says(&page, cx), Some((None, soon.clone())));
    assert!(shown(cx, "vault-touch") && shown(cx, "vault-touch-steps"));
    assert!(!shown(cx, "vault-touch-count"));

    // The PIN goes to the key: the first of three touches. (Three since 25
    // December 2026: the key is asked once more without the PIN, to try
    // whether it needs it, and the page counts what the key really does.
    // Before, this test expected "of 2".)
    key_waits(&page, cx);
    assert_eq!(
        touch_says(&page, cx),
        Some((
            Some("Touch 1 of 3".to_owned()),
            "Touch the key now.".to_owned()
        ))
    );
    let first = bounds(cx, "vault-touch-count");
    // It goes a second time: the page says so, where the first stood.
    key_waits(&page, cx);
    assert_eq!(
        touch_says(&page, cx),
        Some((
            Some("Touch 2 of 3".to_owned()),
            "Touch the key once more: it blinks again.".to_owned()
        ))
    );
    assert!(near(bounds(cx, "vault-touch-count").left(), first.left()));
    // And a third time, without the PIN.
    key_waits(&page, cx);
    assert_eq!(
        touch_says(&page, cx),
        Some((
            Some("Touch 3 of 3".to_owned()),
            "Touch the key once more: it blinks again.".to_owned()
        ))
    );
    // One word more is a fourth touch here: a key that refuses the
    // protection of its PIN is asked once more without it (second review
    // of 25 December 2026, VH2-L5; before, the page stayed at "3 of 3"
    // while the key blinked a fourth time). Fails if `VaultPage::touch_of`
    // caps the count for a key that becomes a way in.
    key_waits(&page, cx);
    assert_eq!(
        touch_says(&page, cx)
            .and_then(|(count, _)| count)
            .as_deref(),
        Some("Touch 4 of 4")
    );
    // A word beyond that is not a fifth touch.
    key_waits(&page, cx);
    assert_eq!(
        touch_says(&page, cx)
            .and_then(|(count, _)| count)
            .as_deref(),
        Some("Touch 3 of 3")
    );
    // Still nothing to press, and nothing typed.
    assert!(!shown(cx, "vault-add-this-key"));
    assert_eq!(typed_all(&page, cx), Typed::default());

    // The key is added: nothing is said about touching it any more.
    set(
        &page,
        cx,
        open_with(vec![master_way(), desk_key()], Some(READY)),
    );
    assert_eq!(touch_says(&page, cx), None);
    assert!(!shown(cx, "vault-touch"));
    assert_eq!(
        done(&page, cx).as_deref(),
        Some("The hardware key is a way into the vault now.")
    );

    // The next request begins before its first touch, not after the last
    // one of the request before.
    send_a_new_key(&page, cx);
    assert_eq!(touch_says(&page, cx), Some((None, soon.clone())));
    key_waits(&page, cx);
    // The key refuses: the count is gone with the request.
    refuse(
        &page,
        cx,
        VaultRefusal::KeyRefused {
            why: KeyRefusal::NotTouched,
            tries: Some(8),
        },
    );
    assert_eq!(touch_says(&page, cx), None);
    assert!(!shown(cx, "vault-touch"));
}

#[gpui::test]
fn opening_with_a_key_says_when_to_touch_it_and_counts_nothing(cx: &mut TestAppContext) {
    let ways = vec![master_way(), desk_key()];
    let (page, cx, _events) = open(cx, locked_with(ways, Some(READY)));
    click(cx, "vault-way-open-1");
    key_answers(&page, cx, READY);
    type_into(cx, "vault-pin", PIN);
    cx.simulate_keystrokes("enter");

    assert_eq!(
        touch_says(&page, cx),
        Some((None, "Touch the key as soon as it blinks.".to_owned()))
    );
    key_waits(&page, cx);
    // One touch needs no count and no steps.
    assert_eq!(
        touch_says(&page, cx),
        Some((None, "Touch the key now.".to_owned()))
    );
    assert!(shown(cx, "vault-touch"));
    assert!(!shown(cx, "vault-touch-count") && !shown(cx, "vault-touch-steps"));
}

#[gpui::test]
fn the_field_of_a_pin_says_that_the_pin_is_kept_nowhere(cx: &mut TestAppContext) {
    // Where a key is added.
    let (page, cx, _events) = open(cx, open_with(vec![master_way()], Some(READY)));
    click(cx, "vault-add-key");
    key_answers(&page, cx, READY);
    let (field, note) = (
        bounds(cx, "vault-pin"),
        bounds(cx, "vault-pin-kept-nowhere"),
    );
    assert!(above(field, note) && near(note.left(), field.left()));
    // It is a sentence of the form like the others: no wider than can be
    // read, however wide the window is.
    let sentence = bounds(cx, "vault-two-touches");
    assert!(
        note.size.width <= sentence.size.width + px(1.),
        "{note:?} beside {sentence:?}"
    );
    // What is wrong with the field takes that place, as under any field.
    type_into(cx, "vault-key-name", "Desk key");
    type_into(cx, "vault-proof-master", MASTER);
    click(cx, "vault-add-this-key");
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("Type the PIN of the key first.")
    );
    assert!(!shown(cx, "vault-pin-kept-nowhere"));
    type_into(cx, "vault-pin", "1");
    assert!(shown(cx, "vault-pin-kept-nowhere"));
}

#[gpui::test]
fn the_field_of_a_pin_says_so_where_a_key_opens_the_vault(cx: &mut TestAppContext) {
    let ways = vec![master_way(), desk_key()];
    let (page, cx, _events) = open(cx, locked_with(ways, Some(READY)));
    click(cx, "vault-way-open-1");
    key_answers(&page, cx, READY);
    let (field, note) = (
        bounds(cx, "vault-pin"),
        bounds(cx, "vault-pin-kept-nowhere"),
    );
    assert!(above(field, note) && near(note.left(), field.left()));
}

#[test]
fn what_the_page_says_of_a_pin_is_what_mimir_does_with_it() {
    let english = mimir_ui::text("vault.pin_kept_nowhere", "en");
    assert_eq!(
        english,
        "Mimir hands the PIN to the key for this one action only and keeps it nowhere: no file, \
         no log. After a wrong PIN nothing more is sent. This field is emptied as soon as the PIN is sent."
    );
    let german = mimir_ui::text("vault.pin_kept_nowhere", "de");
    assert_eq!(
        german,
        "Mimir reicht die PIN nur für diese eine Handlung an den Schlüssel weiter und bewahrt \
         sie nirgends auf: keine Datei, kein Protokoll. Nach einer falschen PIN wird nichts mehr \
         gesendet. Dieses Feld wird geleert, sobald die PIN abgeschickt ist."
    );
    // No more is promised than is so: the library that talks to the key
    // copies the PIN while it works and does not wipe those copies, so
    // the page says nothing about the memory of the machine.
    for text in [english, german] {
        let lower = text.to_lowercase();
        for word in ["memory", "wiped", "speicher", "gelöscht"] {
            assert!(!lower.contains(word), "{text}");
        }
    }
    // Which touch it is.
    let count = |locale| {
        mimir_ui::text("vault.touch_count", locale)
            .replace("%{touch}", "2")
            .replace("%{of}", "3")
    };
    assert_eq!(count("en"), "Touch 2 of 3");
    assert_eq!(count("de"), "Berührung 2 von 3");
}

// Opening with a hardware key.

#[gpui::test]
fn opening_with_a_hardware_key_asks_the_key_before_there_is_a_field_for_its_pin(
    cx: &mut TestAppContext,
) {
    let ways = vec![master_way(), desk_key()];
    let (page, cx, events) = open(cx, locked_with(ways.clone(), Some(READY)));
    // Something is typed for the master password already.
    type_into(cx, "vault-master", "abc");

    click(cx, "vault-way-open-1");

    // The click asks the key how it stands and sends no PIN: none is
    // typed.
    assert_eq!(*events.borrow(), asked_the_key(1));
    assert!(shown(cx, "vault-form-key-unlock"));
    // One form at a time: the field of the master password has made room,
    // and what it held is gone.
    assert!(!shown(cx, "vault-master") && !shown(cx, "vault-unlock"));
    assert_eq!(typed_all(&page, cx), Typed::default());
    // The form names the key the way the list does.
    assert!(shown(cx, "vault-form-way"));
    // Until the key has answered there is no field and nothing to send.
    assert!(shown(cx, "vault-key-asking"));
    assert_eq!(key_says(&page, cx), ["Asking the key\u{2026}"]);
    assert!(!shown(cx, "vault-pin") && !shown(cx, "vault-open-with-key"));
    assert!(shown(cx, "vault-cancel"));

    // The key says that it is there and how many tries it has.
    key_answers(&page, cx, READY);
    assert!(!shown(cx, "vault-key-asking"));
    assert_in_order(
        cx,
        &[
            "vault-state",
            "vault-form-key-unlock",
            "vault-form-way",
            "vault-tries",
            "vault-pin",
            "vault-open-with-key",
            "vault-ways",
        ],
    );
    assert!(before(
        bounds(cx, "vault-open-with-key"),
        bounds(cx, "vault-cancel")
    ));
    // The field is like the others: a row high, where the fields start.
    let field = bounds(cx, "vault-pin");
    assert!(near(field.size.height, px(ROW_HEIGHT)), "{field:?}");
    assert!(near(field.left(), bounds(cx, "vault-tries").left()));

    // The keyboard is in the field. An empty field is not sent.
    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), asked_the_key(1));
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("Type the PIN of the key first.")
    );
    cx.simulate_input(PIN);
    assert_eq!(
        typed_all(&page, cx),
        Typed {
            pin: PIN.len(),
            ..Typed::default()
        }
    );
    assert_eq!(problem(&page, cx), None);
    // The PIN cannot be copied out of its field.
    cx.simulate_keystrokes("ctrl-a ctrl-c ctrl-a ctrl-x");
    assert_eq!(clipboard(cx), None);
    assert_eq!(typed_all(&page, cx).pin, PIN.len());

    cx.simulate_keystrokes("end enter");
    assert_eq!(
        events.borrow().last(),
        Some(&VaultPageEvent::UnlockWithKeyRequested {
            way: DESK.to_owned(),
            pin: secret(PIN),
            confirmed: false,
        })
    );
    assert_eq!(events.borrow().len(), 2);
    // The field is empty as soon as the PIN is on its way.
    assert_eq!(typed_all(&page, cx), Typed::default());
    // While the core waits for the touch, the page says so where the
    // action stood, and takes no second attempt.
    assert!(shown(cx, "vault-touch") && !shown(cx, "vault-open-with-key"));
    cx.simulate_keystrokes("enter");
    cx.simulate_input(PIN);
    cx.simulate_keystrokes("enter");
    assert_eq!(events.borrow().len(), 2, "{:?}", events.borrow());
    // The page did not open anything itself.
    assert_eq!(state(&page, cx), "The vault is locked.");

    // The owner answers: the vault is open. The form is gone, and so is
    // what was typed since.
    set(&page, cx, open_with(ways, Some(READY)));
    assert_eq!(state(&page, cx), "The vault is open.");
    assert!(!shown(cx, "vault-form-key-unlock") && !shown(cx, "vault-pin"));
    assert_eq!(typed_all(&page, cx), Typed::default());
    assert_eq!(events.borrow().len(), 2);
}

#[gpui::test]
fn what_the_key_says_decides_whether_there_is_a_field_for_the_pin(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, locked_with(vec![master_way(), desk_key()], Some(READY)));
    click(cx, "vault-way-open-1");

    // Everything at the key, and what depends on it.
    const AT_THE_KEY: [&str; 12] = [
        "vault-key-asking",
        "vault-key-unavailable",
        "vault-key-none",
        "vault-key-unsupported",
        "vault-tries",
        "vault-few-tries",
        "vault-reserve",
        "vault-run-limit",
        "vault-key-look",
        "vault-yes",
        "vault-pin",
        "vault-open-with-key",
    ];
    fn holds(cx: &mut VisualTestContext, name: &str, expected: &[&str]) {
        for part in expected {
            assert!(AT_THE_KEY.contains(part), "{part} is not at the key");
        }
        for part in AT_THE_KEY {
            assert_eq!(shown(cx, part), expected.contains(&part), "{name}: {part}");
        }
        // The form can be left whatever the key says.
        assert!(shown(cx, "vault-cancel"), "{name}");
    }

    // Asked, and no answer yet.
    holds(cx, "asking", &["vault-key-asking"]);

    // No key is plugged in: the page says so and offers to look again.
    key_answers(&page, cx, KeyStatus::NoKey);
    holds(cx, "no key", &["vault-key-none", "vault-key-look"]);
    assert_eq!(
        key_says(&page, cx),
        ["No hardware key is plugged in. Plug it in, then look again."]
    );

    // A key that cannot do this.
    key_answers(&page, cx, KeyStatus::NotSupported);
    holds(
        cx,
        "not supported",
        &["vault-key-unsupported", "vault-key-look"],
    );
    assert_eq!(
        key_says(&page, cx),
        [
            "Mimir cannot use a key right now. Is more than one plugged in? Leave only one. \
             Otherwise this key cannot do what the vault needs, or does not say how many tries \
             are left. Mimir sends it no PIN."
        ]
    );

    // A key with all its tries: the number, the field and the action.
    key_answers(&page, cx, READY);
    holds(
        cx,
        "ready",
        &["vault-tries", "vault-pin", "vault-open-with-key"],
    );
    assert!(key_says(&page, cx).is_empty());
    let small = bounds(cx, "vault-tries");
    assert!(small.size.height <= px(ROW_HEIGHT), "{small:?}");

    // Few tries: the number is large, and an extra yes is asked for.
    key_answers(&page, cx, FEW);
    holds(
        cx,
        "few tries",
        &[
            "vault-tries",
            "vault-few-tries",
            "vault-pin",
            "vault-yes",
            "vault-open-with-key",
        ],
    );
    let large = bounds(cx, "vault-tries");
    assert!(large.size.height > px(ROW_HEIGHT), "{large:?}");
    assert!(large.size.width > small.size.width, "{large:?}, {small:?}");
    assert_eq!(
        key_says(&page, cx),
        [
            "A wrong PIN takes one of them, and a key without tries locks for good. Mimir sends \
          this PIN only with your yes for this very attempt."
        ]
    );
    assert_in_order(
        cx,
        &[
            "vault-tries",
            "vault-few-tries",
            "vault-pin",
            "vault-yes",
            "vault-open-with-key",
        ],
    );

    // Only the reserve is left: no field at all. The page says why, how
    // the count comes back, and that another way in still opens the vault.
    key_answers(
        &page,
        cx,
        KeyStatus::Ready {
            tries: 3,
            sends: KeySends::NotReserve,
        },
    );
    holds(
        cx,
        "the reserve",
        &["vault-tries", "vault-reserve", "vault-key-look"],
    );
    assert_eq!(
        key_says(&page, cx),
        [
            "Mimir sends no PIN to this key: the tries that are left stay on it as a reserve, so \
             that Mimir is never the reason it locks.",
            "The count comes back when the right PIN is typed once, with the maker's tool or in \
             a browser.",
            "The master password is another way in.",
        ]
    );
    // Only what is a way in is named: a second key of the vault where it
    // has one, no master password where it has none, and nothing where
    // nothing is left. Fails if `other_ways_say` promises without looking.
    let at_reserve = view_of(&page, cx).key;
    for (ways, named) in [
        (
            vec![master_way(), desk_key(), spare_key()],
            vec!["vault.other_way", "vault.other_way_key"],
        ),
        (vec![desk_key(), spare_key()], vec!["vault.other_way_key"]),
        (vec![desk_key()], vec![]),
    ] {
        let before = view_of(&page, cx);
        set(&page, cx, with_ways(before, ways, at_reserve));
        let named: Vec<String> = named
            .into_iter()
            .map(|key| mimir_ui::text(key, "en"))
            .collect();
        assert_eq!(key_says(&page, cx)[2..], named[..]);
    }
    let before = view_of(&page, cx);
    let ways = vec![master_way(), desk_key()];
    set(&page, cx, with_ways(before, ways, at_reserve));
    assert!(above(
        bounds(cx, "vault-tries"),
        bounds(cx, "vault-reserve")
    ));
    // The number is as large there: it is why nothing is sent.
    assert!(bounds(cx, "vault-tries").size.height > px(ROW_HEIGHT));

    // Too many wrong PINs in this run: no field either.
    key_answers(
        &page,
        cx,
        KeyStatus::Ready {
            tries: 6,
            sends: KeySends::NotThisRun,
        },
    );
    holds(cx, "this run", &["vault-tries", "vault-run-limit"]);
    assert_eq!(
        key_says(&page, cx),
        [
            "Two wrong PINs were sent in this run of Mimir. Mimir sends no PIN to any hardware \
             key until it is started again.",
            "The master password is another way in.",
        ]
    );
    // With hardware keys alone nothing opens it in this run: said plainly,
    // however many there are. Fails without `only_keys_say`, or if a second
    // key is named as a way in.
    let over = view_of(&page, cx).key;
    let shut = "Only hardware keys lead into this vault: once it is locked, it stays shut until \
                you start Mimir again.";
    for ways in [vec![desk_key()], vec![desk_key(), spare_key()]] {
        let before = view_of(&page, cx);
        set(&page, cx, with_ways(before, ways, over));
        assert_eq!(key_says(&page, cx)[1..], [shut]);
    }
    let before = view_of(&page, cx);
    let ways = vec![master_way(), desk_key()];
    set(&page, cx, with_ways(before, ways, over));

    // This run cannot talk to hardware keys after all: one line says so.
    key_answers(&page, cx, KeyStatus::Unavailable);
    holds(cx, "unavailable", &["vault-key-unavailable"]);

    // Looking again asks the key and shows nothing of what it said before.
    key_answers(&page, cx, KeyStatus::NoKey);
    let asked = events.borrow().len();
    click(cx, "vault-key-look");
    assert_eq!(events.borrow().len(), asked + 1);
    assert_eq!(
        events.borrow().last(),
        Some(&VaultPageEvent::KeyStatusRequested)
    );
    holds(cx, "looking again", &["vault-key-asking"]);
    key_answers(&page, cx, READY);
    assert!(shown(cx, "vault-pin"));

    // Nothing but questions to the key went out in all of this.
    assert_eq!(*events.borrow(), asked_the_key(asked + 1));
}

#[gpui::test]
fn with_few_tries_left_the_extra_yes_is_needed_for_each_attempt(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, locked_with(vec![master_way(), desk_key()], Some(FEW)));
    click(cx, "vault-way-open-1");
    key_answers(&page, cx, FEW);
    let no_yes = mimir_ui::text("vault.problem_no_yes", "en");
    let unlock = |confirmed: bool| VaultPageEvent::UnlockWithKeyRequested {
        way: DESK.to_owned(),
        pin: secret(PIN),
        confirmed,
    };

    // The yes names the number, and is never chosen beforehand.
    assert_eq!(
        counted("vault.yes", 4),
        "Yes, send this PIN (tries left: 4)"
    );
    assert!(!says_yes(&page, cx));

    // Without it nothing is sent, neither with Enter nor with the action.
    cx.simulate_input(PIN);
    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), asked_the_key(1));
    assert_eq!(problem(&page, cx), Some(no_yes.clone()));
    // Nothing was taken from the field, and the keyboard is on the yes,
    // which says under itself what is missing.
    assert_eq!(typed_all(&page, cx).pin, PIN.len());
    assert!(outlined(cx, "vault-yes"));
    let yes = bounds(cx, "vault-yes");
    let said = bounds(cx, "vault-problem");
    assert!(above(yes, said) && near(said.left(), yes.left()));
    click(cx, "vault-open-with-key");
    assert_eq!(*events.borrow(), asked_the_key(1));

    // The yes is an action of its own. With it the PIN goes out, and the
    // request says that the user said yes.
    click(cx, "vault-yes");
    assert!(says_yes(&page, cx));
    assert_eq!(problem(&page, cx), None);
    // It can be taken back.
    click(cx, "vault-yes");
    assert!(!says_yes(&page, cx));
    cx.simulate_keystrokes("space");
    assert!(says_yes(&page, cx));
    click(cx, "vault-open-with-key");
    assert_eq!(events.borrow().last(), Some(&unlock(true)));
    assert_eq!(events.borrow().len(), 2);
    assert_eq!(typed_all(&page, cx), Typed::default());
    // A yes is for one attempt: it is gone with the request.
    assert!(!says_yes(&page, cx));

    // The key says that the PIN was wrong. Nothing is sent again by
    // itself: the page asks the key how it stands, and that is all.
    refuse(
        &page,
        cx,
        VaultRefusal::KeyRefused {
            why: KeyRefusal::WrongPin,
            tries: Some(4),
        },
    );
    assert_eq!(events.borrow().len(), 3);
    assert_eq!(
        events.borrow().last(),
        Some(&VaultPageEvent::KeyStatusRequested)
    );
    assert!(!shown(cx, "vault-pin"), "not before the key has answered");
    key_answers(&page, cx, FEW);
    // The yes is not remembered: the next attempt needs its own.
    assert!(!says_yes(&page, cx));
    cx.simulate_input(PIN);
    click(cx, "vault-open-with-key");
    assert_eq!(events.borrow().len(), 3);
    assert_eq!(problem(&page, cx), Some(no_yes));
    click(cx, "vault-yes");
    click(cx, "vault-open-with-key");
    assert_eq!(events.borrow().last(), Some(&unlock(true)));
    assert_eq!(events.borrow().len(), 4);

    // The yes is gone as well when the key says something else about
    // itself, and when the form is left.
    refuse(
        &page,
        cx,
        VaultRefusal::KeyRefused {
            why: KeyRefusal::NotTouched,
            tries: Some(4),
        },
    );
    key_answers(&page, cx, FEW);
    click(cx, "vault-yes");
    assert!(says_yes(&page, cx));
    click(cx, "vault-cancel");
    click(cx, "vault-way-open-1");
    key_answers(&page, cx, FEW);
    assert!(!says_yes(&page, cx));
    click(cx, "vault-yes");
    // The owner looks anew and the key says the same: the yes stands.
    key_answers(&page, cx, FEW);
    assert!(says_yes(&page, cx));
    // Another number is another question.
    key_answers(
        &page,
        cx,
        KeyStatus::Ready {
            tries: 5,
            sends: KeySends::AfterYes,
        },
    );
    assert!(!says_yes(&page, cx));
    // Two requests with a PIN went out, each with its own yes, and four
    // questions to the key.
    assert_eq!(events.borrow().len(), 6, "{:?}", events.borrow());
}

#[gpui::test]
fn what_was_said_to_an_attempt_at_the_key_is_shown_in_its_own_words_with_the_tries(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx, locked_with(vec![master_way(), desk_key()], Some(READY)));
    click(cx, "vault-way-open-1");
    key_answers(&page, cx, READY);

    let held = |why, tries| VaultRefusal::KeyHeld { why, tries };
    let refused = |why, tries| VaultRefusal::KeyRefused { why, tries };
    let cases = [
        // Mimir did not send the PIN: nothing is lost, and the page says
        // so each time.
        (
            held(KeyHeld::TriesUnknown, None),
            "Mimir sent no PIN: it could not read how many tries are left on the key. No try is \
             gone.",
        ),
        (
            held(KeyHeld::Reserve, Some(3)),
            "Mimir sent no PIN: only the reserve is left on the key. No try is gone. Tries left \
             on the key: 3.",
        ),
        (
            held(KeyHeld::RunLimit, Some(6)),
            "Mimir sent no PIN: too many wrong ones were sent to hardware keys in this run. No \
             try is gone. Tries left on the key: 6.",
        ),
        (
            held(KeyHeld::NotAPin, Some(8)),
            "Mimir sent nothing: this cannot be a PIN. A PIN has at least four characters and at \
             most 63 bytes. No try is gone. Tries left on the key: 8.",
        ),
        (
            held(KeyHeld::Unconfirmed, Some(4)),
            "Mimir sent no PIN: few tries are left, and the yes for this attempt was missing. No \
             try is gone. Tries left on the key: 4.",
        ),
        // The key refused: what it said, and what is left on it.
        (
            refused(KeyRefusal::WrongPin, Some(7)),
            "The key says that this PIN is wrong. Tries left on the key: 7.",
        ),
        (
            refused(KeyRefusal::WrongPin, None),
            "The key says that this PIN is wrong. How many tries are left on the key could not \
             be read.",
        ),
        (
            refused(KeyRefusal::NeedsReplug, Some(5)),
            "The key takes no PIN until it is unplugged and plugged in again. Tries left on the \
             key: 5.",
        ),
        (
            refused(KeyRefusal::Locked, Some(0)),
            "The key is locked: no try is left on it. Only resetting the key helps, and that \
             deletes everything on it. Tries left on the key: 0. The master password is another \
             way in.",
        ),
        (
            refused(KeyRefusal::NotTouched, Some(8)),
            "The key was not touched in time. Tries left on the key: 8.",
        ),
        (
            refused(KeyRefusal::NotSupported, None),
            "This key cannot do what the vault needs, or it has no PIN yet. Set a PIN with the \
             maker's tool, then try again.",
        ),
        (
            refused(KeyRefusal::NoKey, None),
            "No hardware key answered. Plug the key in and try again.",
        ),
        (
            refused(KeyRefusal::Other, None),
            "That did not work at the hardware key, and Mimir does not know why. If more than one \
             is plugged in, leave only one. How many tries are left on the key could not be read.",
        ),
    ];
    let mut said_so_far = BTreeSet::new();
    for (count, (refusal, words)) in cases.into_iter().enumerate() {
        // One attempt: a PIN typed for it, sent once.
        type_into(cx, "vault-pin", PIN);
        click(cx, "vault-open-with-key");
        let sent = events.borrow().len();
        assert_eq!(sent, 1 + 2 * count + 1, "{refusal:?}");
        assert!(shown(cx, "vault-touch"), "{refusal:?}");

        refuse(&page, cx, refusal);

        assert_eq!(problem(&page, cx).as_deref(), Some(words), "{refusal:?}");
        assert!(said_so_far.insert(words), "{words} was said before");
        // Nothing was sent again by itself. The page asked the key how it
        // stands, which costs no try, and shows no field before it knows.
        assert_eq!(events.borrow().len(), sent + 1, "{refusal:?}");
        assert_eq!(
            events.borrow().last(),
            Some(&VaultPageEvent::KeyStatusRequested),
            "{refusal:?}"
        );
        assert!(!shown(cx, "vault-pin") && !shown(cx, "vault-touch"));
        // The page keeps no PIN to try again.
        assert_eq!(typed_all(&page, cx), Typed::default(), "{refusal:?}");
        // It is said in the form, at the key, and not under the band.
        let said = bounds(cx, "vault-problem");
        assert!(inside(said, bounds(cx, "vault-main")), "{refusal:?}");
        assert!(above(bounds(cx, "vault-form-key-unlock"), said));
        assert!(above(said, bounds(cx, "vault-cancel")), "{refusal:?}");

        // The key answers, and the field is there again, empty. What was
        // said stays to be read until the next attempt leaves.
        key_answers(&page, cx, READY);
        assert!(shown(cx, "vault-pin"), "{refusal:?}");
        assert_eq!(problem(&page, cx).as_deref(), Some(words), "{refusal:?}");
        assert!(above(bounds(cx, "vault-problem"), bounds(cx, "vault-pin")));
        cx.simulate_input("12");
        assert_eq!(typed_all(&page, cx).pin, 2, "the keyboard is in the field");
        assert_eq!(problem(&page, cx).as_deref(), Some(words), "{refusal:?}");
    }

    // The key answered, but it is no key of this vault; and another
    // request is at the key. Each in its own words, at the key as well.
    type_into(cx, "vault-pin", PIN);
    click(cx, "vault-open-with-key");
    refuse(&page, cx, VaultRefusal::NotThisKey);
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("The key answered, but it is not a key of this vault.")
    );
    key_answers(&page, cx, READY);
    assert!(above(bounds(cx, "vault-problem"), bounds(cx, "vault-pin")));
    type_into(cx, "vault-pin", PIN);
    click(cx, "vault-open-with-key");
    assert_eq!(problem(&page, cx), None, "a new attempt takes it back");
    refuse(&page, cx, VaultRefusal::Busy);
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("Another request is at the hardware key. Wait for its answer, then try again.")
    );
    // A key that is busy is not asked on top of that.
    assert_eq!(
        events.borrow().last(),
        Some(&VaultPageEvent::UnlockWithKeyRequested {
            way: DESK.to_owned(),
            pin: secret(PIN),
            confirmed: false,
        })
    );
    assert!(shown(cx, "vault-pin") && shown(cx, "vault-open-with-key"));

    // Once the form is left, a late word of the key is said under the
    // band: no form is there to say it in.
    click(cx, "vault-cancel");
    assert_eq!(problem(&page, cx), None);
    refuse(
        &page,
        cx,
        VaultRefusal::KeyRefused {
            why: KeyRefusal::NotTouched,
            tries: Some(8),
        },
    );
    let said = bounds(cx, "vault-problem");
    assert!(near(said.top(), bounds(cx, "vault-band").bottom()));
    assert!(above(said, bounds(cx, "vault-main")));
}

// Adding a hardware key.

#[gpui::test]
fn adding_a_hardware_key_takes_a_name_a_proof_and_the_pin_and_says_that_it_asks_twice(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx, open_with(vec![master_way()], Some(READY)));

    click(cx, "vault-add-key");

    // The key is asked first. Until it has answered there is nothing to
    // type.
    assert_eq!(*events.borrow(), asked_the_key(1));
    assert!(shown(cx, "vault-form-add-key") && shown(cx, "vault-key-asking"));
    for part in [
        "vault-key-name",
        "vault-proof-master",
        "vault-pin",
        "vault-add-this-key",
        "vault-add-key",
    ] {
        assert!(!shown(cx, part), "{part}");
    }

    key_answers(&page, cx, READY);
    // From the top: what the key says, the name, why a way in is asked for
    // once more and the field for it, that the key asks twice, the PIN,
    // and the action. The sentence about the two touches stands before the
    // field whose content starts the first of them.
    assert_in_order(
        cx,
        &[
            "vault-state",
            "vault-form-add-key",
            "vault-tries",
            "vault-key-name",
            "vault-why-proof",
            "vault-proof-master",
            "vault-two-touches",
            "vault-pin",
            "vault-add-this-key",
            "vault-ways",
        ],
    );
    assert!(before(
        bounds(cx, "vault-add-this-key"),
        bounds(cx, "vault-cancel")
    ));
    // The fields stand one under the other.
    let name = bounds(cx, "vault-key-name");
    for field in ["vault-proof-master", "vault-pin"] {
        let field_bounds = bounds(cx, field);
        assert!(near(field_bounds.left(), name.left()), "{field}");
        assert!(near(field_bounds.size.width, name.size.width), "{field}");
    }

    // The action says what is missing, field by field, and sends nothing.
    click(cx, "vault-add-this-key");
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("Give the key a name first.")
    );
    let said = bounds(cx, "vault-problem");
    assert!(above(name, said) && near(said.left(), name.left()));
    // The keyboard is in the field that is missing.
    cx.simulate_input("Desk key");
    assert_eq!(typed_all(&page, cx).name, "Desk key".len());
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("Type the master password first.")
    );
    click(cx, "vault-add-this-key");
    cx.simulate_input(MASTER);
    assert_eq!(typed_all(&page, cx).master, MASTER.len());
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("Type the PIN of the key first.")
    );
    let pin = bounds(cx, "vault-pin");
    let said = bounds(cx, "vault-problem");
    assert!(above(pin, said) && near(said.left(), pin.left()));
    assert_eq!(*events.borrow(), asked_the_key(1));
    // A name of spaces is no name.
    type_into(cx, "vault-key-name", "   ");
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("Give the key a name first.")
    );
    type_into(cx, "vault-key-name", "Desk key");
    type_into(cx, "vault-pin", PIN);
    assert_eq!(problem(&page, cx), None);
    assert!(!shown(cx, "vault-problem"));

    // Enter in the last field is the action.
    cx.simulate_keystrokes("enter");
    assert_eq!(
        events.borrow().last(),
        Some(&VaultPageEvent::AddKeyRequested {
            proof: VaultProof::Master {
                master: secret(MASTER),
            },
            name: "Desk key".to_owned(),
            pin: secret(PIN),
            confirmed: false,
        })
    );
    assert_eq!(events.borrow().len(), 2);
    // Every field is empty as soon as the request has left.
    assert_eq!(typed_all(&page, cx), Typed::default());
    // The page says what goes on at the key where the action stood. There
    // is nothing to press a second time.
    assert!(shown(cx, "vault-touch") && !shown(cx, "vault-add-this-key"));
    cx.simulate_keystrokes("enter");
    assert_eq!(events.borrow().len(), 2);
    // Nothing was added by the page itself.
    assert_eq!(way_lines(&page, cx).len(), 1);

    // The core refuses the proof: said at its field, and nothing changed.
    refuse(&page, cx, VaultRefusal::WrongProof);
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("This is not the master password of the vault. Nothing was changed.")
    );
    let field = bounds(cx, "vault-proof-master");
    let said = bounds(cx, "vault-problem");
    assert!(above(field, said) && near(said.left(), field.left()));
    assert!(shown(cx, "vault-add-this-key") && !shown(cx, "vault-touch"));
    // A proof that was refused learns nothing from the key: it is not
    // asked again for that.
    assert_eq!(events.borrow().len(), 2);
    // The sentence was about what the field held.
    type_into(cx, "vault-proof-master", MASTER);
    assert_eq!(problem(&page, cx), None);

    // The core does not take the name: said at the name.
    type_into(cx, "vault-key-name", "Desk key");
    type_into(cx, "vault-pin", PIN);
    click(cx, "vault-add-this-key");
    assert_eq!(events.borrow().len(), 3);
    refuse(&page, cx, VaultRefusal::NameRefused);
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some(
            "The vault did not take this: the name cannot be used, or the vault has as many ways \
             in as it can hold."
        )
    );
    let name = bounds(cx, "vault-key-name");
    assert!(above(name, bounds(cx, "vault-problem")));

    // The third time it is taken. The owner answers with the ways as they
    // are now: the form is gone, the key is in the list, and the page says
    // what was done.
    type_into(cx, "vault-key-name", "Desk key");
    type_into(cx, "vault-proof-master", MASTER);
    type_into(cx, "vault-pin", PIN);
    click(cx, "vault-add-this-key");
    assert_eq!(events.borrow().len(), 4);
    set(
        &page,
        cx,
        open_with(vec![master_way(), desk_key()], Some(READY)),
    );
    assert!(!shown(cx, "vault-form-add-key") && !shown(cx, "vault-pin"));
    assert_eq!(way_lines(&page, cx).len(), 2);
    assert_eq!(
        done(&page, cx).as_deref(),
        Some("The hardware key is a way into the vault now.")
    );
    let said = bounds(cx, "vault-done");
    assert!(above(bounds(cx, "vault-state"), said));
    assert!(above(said, bounds(cx, "vault-ways")));
    assert!(shown(cx, "vault-add-key"), "the actions are back");
    // It is said until something else is asked for.
    click(cx, "vault-add-key");
    assert_eq!(done(&page, cx), None);
    assert!(!shown(cx, "vault-done"));
}

#[gpui::test]
fn enter_in_a_form_goes_on_to_the_next_field_while_that_is_empty(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, open_with(vec![master_way()], Some(READY)));
    click(cx, "vault-add-key");
    key_answers(&page, cx, READY);

    // The keyboard starts in the first field of the form. Enter goes on,
    // and nothing is said to be wrong on the way.
    cx.simulate_input("Desk key");
    cx.simulate_keystrokes("enter");
    cx.simulate_input(MASTER);
    cx.simulate_keystrokes("enter");
    cx.simulate_input(PIN);
    assert_eq!(
        typed_all(&page, cx),
        Typed {
            name: "Desk key".len(),
            master: MASTER.len(),
            pin: PIN.len(),
            ..Typed::default()
        }
    );
    assert_eq!(problem(&page, cx), None);
    assert_eq!(*events.borrow(), asked_the_key(1));
    cx.simulate_keystrokes("enter");
    assert_eq!(events.borrow().len(), 2);
    assert!(matches!(
        events.borrow().last(),
        Some(VaultPageEvent::AddKeyRequested { .. })
    ));
}

// Removing a way.

#[gpui::test]
fn removing_a_way_asks_for_a_proof_and_then_whether_this_way_is_meant(cx: &mut TestAppContext) {
    let ways = vec![master_way(), desk_key()];
    let (page, cx, events) = open(cx, open_with(ways.clone(), Some(READY)));

    click(cx, "vault-way-remove-1");

    // The click removes nothing, and asks nobody: the master password is
    // the proof, and no key is needed for that.
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    assert!(shown(cx, "vault-form-remove"));
    // The form names the way, says why a way in is asked for once more,
    // and asks whether this way is meant. The answer that removes stands
    // before the one that keeps.
    assert_in_order(
        cx,
        &[
            "vault-state",
            "vault-form-remove",
            "vault-form-way",
            "vault-why-proof",
            "vault-proof-master",
            "vault-remove-question",
            "vault-remove-yes",
            "vault-ways",
        ],
    );
    assert!(before(
        bounds(cx, "vault-remove-yes"),
        bounds(cx, "vault-remove-no")
    ));
    assert_eq!(
        mimir_ui::text("vault.remove_question_key", "en"),
        "Remove this hardware key as a way into the vault?"
    );
    assert_eq!(
        mimir_ui::text("vault.remove_question_master", "en"),
        "Remove the master password as a way into the vault?"
    );
    // No key is asked about, and none has a say.
    for part in ["vault-tries", "vault-pin", "vault-proof-pin", "vault-yes"] {
        assert!(!shown(cx, part), "{part}");
    }

    // Without a proof nothing is sent.
    click(cx, "vault-remove-yes");
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("Type the master password first.")
    );
    // The keyboard is in the field of the proof.
    cx.simulate_input(MASTER);
    assert_eq!(typed_all(&page, cx).master, MASTER.len());
    assert_eq!(problem(&page, cx), None);

    // Enter in the field removes nothing: it goes to the answer that
    // keeps. Enter twice is no way to remove a way in.
    cx.simulate_keystrokes("enter");
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    assert!(outlined(cx, "vault-remove-no") && !outlined(cx, "vault-remove-yes"));
    // The answer that removes is one step back, and has to be chosen.
    cx.simulate_keystrokes("shift-tab");
    assert!(outlined(cx, "vault-remove-yes"));
    cx.simulate_keystrokes("enter");
    assert_eq!(
        *events.borrow(),
        [VaultPageEvent::RemoveWayRequested {
            proof: VaultProof::Master {
                master: secret(MASTER),
            },
            way: DESK.to_owned(),
        }]
    );
    assert_eq!(typed_all(&page, cx), Typed::default());
    assert!(shown(cx, "vault-working") && !shown(cx, "vault-remove-yes"));
    // The way is there until the owner takes it away.
    assert_eq!(way_lines(&page, cx).len(), 2);

    // The core refuses: too few ways would be left. The page says what
    // would be left and what a vault needs.
    refuse(&page, cx, VaultRefusal::TooFewWays);
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some(
            "This way in stays. Without it these would be left: the master password. A vault \
             needs a master password, or at least two hardware keys in this list. The master \
             password goes only where Mimir knows them to be different devices."
        )
    );
    // It is said at the answers, and the form is as it was.
    let said = bounds(cx, "vault-problem");
    assert!(above(bounds(cx, "vault-remove-question"), said));
    assert!(above(said, bounds(cx, "vault-remove-no")));
    assert!(shown(cx, "vault-remove-yes") && !shown(cx, "vault-working"));

    // The answer that keeps leaves the form and sends nothing. The
    // keyboard is back where the form was opened from.
    click(cx, "vault-remove-no");
    assert!(!shown(cx, "vault-form-remove"));
    assert_eq!(problem(&page, cx), None);
    assert_eq!(events.borrow().len(), 1);
    assert!(outlined(cx, "vault-way-remove-1"));

    // Without the master password the key alone would be left: the core
    // would always refuse, so the page does not offer it.
    assert!(!shown(cx, "vault-way-remove-0"));

    // What would be left is said of the way the form is about. With two
    // keys beside it the master password may go; should the core refuse
    // all the same (the ways changed meanwhile), the page names the keys.
    let three = vec![master_way(), desk_key(), spare_key()];
    set(&page, cx, open_with(three, Some(READY)));
    click(cx, "vault-way-remove-0");
    cx.simulate_input(MASTER);
    click(cx, "vault-remove-yes");
    assert_eq!(
        events.borrow().last(),
        Some(&VaultPageEvent::RemoveWayRequested {
            proof: VaultProof::Master {
                master: secret(MASTER),
            },
            way: MASTER_WAY.to_owned(),
        })
    );
    refuse(&page, cx, VaultRefusal::TooFewWays);
    let said = problem(&page, cx).unwrap_or_default();
    assert!(
        said.contains(
            "these would be left: the hardware key Desk key, the hardware key Spare key."
        ),
        "{said}"
    );

    // This time the core removes the way: the owner answers with the ways
    // that are left, the form is gone, and the page says what was done.
    cx.simulate_input(MASTER);
    click(cx, "vault-remove-yes");
    assert_eq!(events.borrow().len(), 3);
    set(
        &page,
        cx,
        open_with(vec![desk_key(), spare_key()], Some(READY)),
    );
    assert!(!shown(cx, "vault-form-remove"));
    assert_eq!(way_lines(&page, cx).len(), 2);
    assert_eq!(done(&page, cx).as_deref(), Some("The way in is removed."));

    // A form about a way that is gone is gone with it.
    set(&page, cx, open_with(ways, Some(READY)));
    click(cx, "vault-way-remove-1");
    assert!(shown(cx, "vault-form-remove"));
    cx.simulate_input("abc");
    set(&page, cx, open_with(vec![master_way()], Some(READY)));
    assert!(!shown(cx, "vault-form-remove"));
    assert_eq!(typed_all(&page, cx), Typed::default());
}

#[gpui::test]
fn without_a_master_password_a_hardware_key_is_the_proof(cx: &mut TestAppContext) {
    let ways = vec![desk_key(), spare_key(), key_way("w-key-third", "Third key")];
    let (page, cx, events) = open(cx, open_with(ways, Some(READY)));

    click(cx, "vault-way-remove-2");

    // A key is the proof here, so the key is asked first.
    assert_eq!(*events.borrow(), asked_the_key(1));
    assert!(shown(cx, "vault-form-remove") && shown(cx, "vault-key-asking"));
    assert!(!shown(cx, "vault-proof-master") && !shown(cx, "vault-proof-pin"));
    // Which key proves is chosen among the keys that are ways in. The
    // first is chosen until the user says otherwise.
    for index in 0..3 {
        assert!(shown(cx, &format!("vault-proof-key-{index}")), "{index}");
    }
    assert!(!shown(cx, "vault-proof-key-3"));
    // Without a key that takes a PIN there is nothing to send.
    assert!(!shown(cx, "vault-remove-yes") && shown(cx, "vault-remove-no"));

    key_answers(&page, cx, FEW);
    assert_in_order(
        cx,
        &[
            "vault-form-remove",
            "vault-form-way",
            "vault-why-proof",
            "vault-proof-key-0",
            "vault-tries",
            "vault-few-tries",
            "vault-proof-pin",
            "vault-yes",
            "vault-remove-question",
            "vault-remove-yes",
        ],
    );
    // The keyboard is in the field for the PIN of the proving key.
    cx.simulate_input(PIN);
    assert_eq!(
        typed_all(&page, cx),
        Typed {
            proof_pin: PIN.len(),
            ..Typed::default()
        }
    );

    // Few tries are left: the proof goes out only with the extra yes.
    click(cx, "vault-remove-yes");
    assert_eq!(*events.borrow(), asked_the_key(1));
    assert_eq!(
        problem(&page, cx),
        Some(mimir_ui::text("vault.problem_no_yes", "en"))
    );
    // The second key is chosen, and the yes is given.
    click(cx, "vault-proof-key-1");
    click(cx, "vault-yes");
    click(cx, "vault-remove-yes");
    assert_eq!(
        events.borrow().last(),
        Some(&VaultPageEvent::RemoveWayRequested {
            proof: VaultProof::Key {
                way: SPARE.to_owned(),
                pin: secret(PIN),
                confirmed: true,
            },
            way: "w-key-third".to_owned(),
        })
    );
    assert_eq!(events.borrow().len(), 2);
    assert_eq!(typed_all(&page, cx), Typed::default());
    // The proof needs a touch: the page says so.
    assert!(shown(cx, "vault-touch") && !shown(cx, "vault-remove-yes"));

    // What the key says to the proof is shown at the key, and the key is
    // asked before there is a field again.
    refuse(
        &page,
        cx,
        VaultRefusal::KeyRefused {
            why: KeyRefusal::WrongPin,
            tries: Some(3),
        },
    );
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("The key says that this PIN is wrong. Tries left on the key: 3.")
    );
    assert_eq!(events.borrow().len(), 3);
    assert!(!shown(cx, "vault-proof-pin"));
    // Only the reserve is left now: no field, and no action that removes.
    key_answers(
        &page,
        cx,
        KeyStatus::Ready {
            tries: 3,
            sends: KeySends::NotReserve,
        },
    );
    assert!(shown(cx, "vault-reserve"));
    assert!(!shown(cx, "vault-proof-pin") && !shown(cx, "vault-remove-yes"));
    assert!(shown(cx, "vault-remove-no"));

    // A proof the core does not accept is said of the key.
    click(cx, "vault-remove-no");
    click(cx, "vault-way-remove-2");
    key_answers(&page, cx, READY);
    cx.simulate_input(PIN);
    click(cx, "vault-remove-yes");
    assert_eq!(
        events.borrow().last(),
        Some(&VaultPageEvent::RemoveWayRequested {
            proof: VaultProof::Key {
                way: SPARE.to_owned(),
                pin: secret(PIN),
                confirmed: false,
            },
            way: "w-key-third".to_owned(),
        }),
        "the key that was chosen stays chosen, the yes does not"
    );
    refuse(&page, cx, VaultRefusal::WrongProof);
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("This key did not prove a way into the vault. Nothing was changed.")
    );

    // Adding a key there begins with the key that proves, alone. (Before 29
    // December 2026 one form asked for the PIN of the proving key and that
    // of the new one; the two would have had to be at the port in one
    // request.) What follows is in `vault_page_by_key.rs`.
    click(cx, "vault-remove-no");
    click(cx, "vault-add-key");
    key_answers(&page, cx, READY);
    assert_in_order(
        cx,
        &[
            "vault-form-add-key",
            "vault-swap-first",
            "vault-why-proof",
            "vault-proof-key-0",
            "vault-tries",
            "vault-proof-pin",
            "vault-prove-key",
        ],
    );
    for later in ["vault-key-name", "vault-pin", "vault-add-this-key"] {
        assert!(!shown(cx, later), "{later}");
    }
    type_into(cx, "vault-proof-pin", PIN);
    click(cx, "vault-prove-key");
    assert_eq!(
        events.borrow().last(),
        Some(&VaultPageEvent::ProveForNewKeyRequested {
            way: SPARE.to_owned(),
            pin: secret(PIN),
            confirmed: false,
        })
    );
    assert_eq!(typed_all(&page, cx), Typed::default());
}

// Changing the master password.

#[gpui::test]
fn the_master_password_is_changed_with_the_old_one_once_and_the_new_one_twice(
    cx: &mut TestAppContext,
) {
    // A locked vault: the vault does not have to be open for this.
    let view = locked_with(vec![master_way(), desk_key()], Some(READY));
    let (page, cx, events) = open(cx, view.clone());
    type_into(cx, "vault-master", "abc");

    click(cx, "vault-change-password");

    // Nothing is asked of anybody yet, and no key has a say.
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    assert!(shown(cx, "vault-form-change"));
    // The field that opens the vault has made room, and is empty.
    assert!(!shown(cx, "vault-master") && !shown(cx, "vault-unlock"));
    assert_eq!(typed_all(&page, cx), Typed::default());
    // The old one once, the new one twice, with the rule under the new
    // one before anybody fails it.
    assert_in_order(
        cx,
        &[
            "vault-state",
            "vault-form-change",
            "vault-old",
            "vault-new",
            "vault-rule",
            "vault-new-again",
            "vault-change",
            "vault-ways",
        ],
    );
    assert!(before(
        bounds(cx, "vault-change"),
        bounds(cx, "vault-cancel")
    ));
    for part in ["vault-tries", "vault-pin", "vault-why-proof", "vault-yes"] {
        assert!(!shown(cx, part), "{part}");
    }

    // Nothing typed: the old one is missing.
    click(cx, "vault-change");
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("Type the old master password first.")
    );
    let old = bounds(cx, "vault-old");
    let said = bounds(cx, "vault-problem");
    assert!(above(old, said) && near(said.left(), old.left()));
    // The keyboard is in that field.
    cx.simulate_input(OTHER);
    assert_eq!(typed_all(&page, cx).master, OTHER.len());

    // A new one that is too short is told so in the place of the rule.
    type_into(cx, "vault-new", SHORT);
    type_into(cx, "vault-new-again", SHORT);
    click(cx, "vault-change");
    assert_eq!(problem(&page, cx), Some(with_count("vault.problem_short")));
    let new = bounds(cx, "vault-new");
    let said = bounds(cx, "vault-problem");
    assert!(above(new, said) && above(said, bounds(cx, "vault-new-again")));
    assert!(!shown(cx, "vault-rule"), "the problem says the rule");

    // The two new ones have to be the same.
    type_into(cx, "vault-new", MASTER);
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("The two entries are not the same.")
    );
    let again = bounds(cx, "vault-new-again");
    let said = bounds(cx, "vault-problem");
    assert!(above(again, said) && near(said.left(), again.left()));
    assert!(shown(cx, "vault-rule"));
    click(cx, "vault-change");
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    // The keyboard is in the second field, with what it holds selected.
    cx.simulate_input(MASTER);
    assert_eq!(
        typed_all(&page, cx),
        Typed {
            master: OTHER.len(),
            new: MASTER.len(),
            again: MASTER.len(),
            ..Typed::default()
        }
    );
    assert_eq!(problem(&page, cx), None);

    // Now it is sent: the old one and the new one, once.
    cx.simulate_keystrokes("enter");
    assert_eq!(
        *events.borrow(),
        [VaultPageEvent::ChangePasswordRequested {
            old: secret(OTHER),
            new: secret(MASTER),
        }]
    );
    assert_eq!(typed_all(&page, cx), Typed::default());
    assert!(shown(cx, "vault-working") && !shown(cx, "vault-change"));
    cx.simulate_keystrokes("enter");
    assert_eq!(events.borrow().len(), 1);

    // The old one was wrong: said at its field, and gone when something
    // else is typed there.
    refuse(&page, cx, VaultRefusal::Wrong);
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("This is not the master password of the vault.")
    );
    let old = bounds(cx, "vault-old");
    let said = bounds(cx, "vault-problem");
    assert!(above(old, said) && near(said.left(), old.left()));
    assert!(shown(cx, "vault-change") && !shown(cx, "vault-working"));
    type_into(cx, "vault-old", MASTER);
    assert_eq!(problem(&page, cx), None);

    // With the right one the core changes it. The owner says how the
    // vault stands, which is as before: the form is gone, and the page
    // says what was done.
    type_into(cx, "vault-new", OTHER);
    type_into(cx, "vault-new-again", OTHER);
    click(cx, "vault-change");
    assert_eq!(
        events.borrow().last(),
        Some(&VaultPageEvent::ChangePasswordRequested {
            old: secret(MASTER),
            new: secret(OTHER),
        })
    );
    set(&page, cx, view);
    assert!(!shown(cx, "vault-form-change"));
    assert_eq!(
        done(&page, cx).as_deref(),
        Some("The master password is changed. Every other way in opens the vault as before.")
    );
    assert!(shown(cx, "vault-done"));
    // The vault is as locked as it was, with its field back and empty.
    assert_eq!(state(&page, cx), "The vault is locked.");
    assert!(shown(cx, "vault-master") && shown(cx, "vault-change-password"));
    assert_eq!(typed_all(&page, cx), Typed::default());
    assert_eq!(events.borrow().len(), 2);

    // It works the same while the vault is open.
    set(&page, cx, open_with(vec![master_way()], Some(READY)));
    click(cx, "vault-change-password");
    assert!(shown(cx, "vault-form-change") && shown(cx, "vault-old"));
}

// Deleting the vault.

#[gpui::test]
fn deleting_the_vault_needs_a_proof_and_its_name_typed_out(cx: &mut TestAppContext) {
    let ways = vec![master_way(), desk_key()];
    let (page, cx, events) = open(cx, open_with(ways, Some(READY)));

    // What deletes stands last on the page, under everything that is used
    // more often, and says there what it does. Who has no way in any more
    // is told where the vault is and that it can be removed by hand.
    assert_in_order(
        cx,
        &[
            "vault-ways",
            "vault-kept",
            "vault-row-3",
            "vault-delete-section",
            "vault-delete-about",
            "vault-delete-vault",
            "vault-delete-by-hand",
        ],
    );
    assert!(!inside(
        bounds(cx, "vault-delete-vault"),
        bounds(cx, "vault-band")
    ));

    click(cx, "vault-delete-vault");

    // The click deletes nothing.
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    assert!(shown(cx, "vault-form-delete"));
    // The section is the form now.
    assert!(!shown(cx, "vault-delete-section") && !shown(cx, "vault-delete-vault"));
    // It says first how many secrets are lost and that they do not come
    // back. Then: the proof, the name as it has to be typed, and its
    // field.
    assert_eq!(view_of(&page, cx).kept.len(), 4);
    assert_in_order(
        cx,
        &[
            "vault-state",
            "vault-form-delete",
            "vault-delete-loses",
            "vault-why-proof",
            "vault-proof-master",
            "vault-delete-name",
            "vault-delete-name-field",
            "vault-delete-not-yet",
            "vault-delete-vault-no",
            "vault-delete-by-hand",
            "vault-ways",
        ],
    );
    // The action that deletes is not there.
    assert!(!shown(cx, "vault-delete-vault-yes"));

    // The keyboard is in the field of the proof. A proof alone is not
    // enough.
    cx.simulate_input(MASTER);
    assert_eq!(typed_all(&page, cx).master, MASTER.len());
    assert!(!shown(cx, "vault-delete-vault-yes"));
    // Enter goes on to the name.
    cx.simulate_keystrokes("enter");
    cx.simulate_input("vaul");
    assert_eq!(typed_all(&page, cx).name, 4);
    // A name that is not the name: no action, and Enter deletes nothing.
    // It goes to the answer that keeps.
    assert!(!shown(cx, "vault-delete-vault-yes"));
    cx.simulate_keystrokes("enter");
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    assert!(outlined(cx, "vault-delete-vault-no"));
    for wrong in ["Vault", "vault ", "vaultt", ""] {
        type_into(cx, "vault-delete-name-field", wrong);
        assert!(!shown(cx, "vault-delete-vault-yes"), "{wrong:?}");
        cx.simulate_keystrokes("enter");
    }
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());

    // The name alone is not enough either.
    type_into(cx, "vault-proof-master", "");
    type_into(cx, "vault-delete-name-field", VAULT);
    assert!(!shown(cx, "vault-delete-vault-yes"));

    // With both, and only then, the action that deletes is there to be
    // chosen. It stands before the answer that keeps, which is where the
    // keyboard goes.
    type_into(cx, "vault-proof-master", MASTER);
    assert!(shown(cx, "vault-delete-vault-yes") && !shown(cx, "vault-delete-not-yet"));
    assert!(before(
        bounds(cx, "vault-delete-vault-yes"),
        bounds(cx, "vault-delete-vault-no")
    ));
    // Enter in either field still deletes nothing.
    cx.simulate_keystrokes("enter");
    assert!(outlined(cx, "vault-delete-vault-no"));
    click(cx, "vault-delete-name-field");
    cx.simulate_keystrokes("enter");
    assert!(outlined(cx, "vault-delete-vault-no"));
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    // One character less, and the action is gone again.
    click(cx, "vault-delete-name-field");
    cx.simulate_keystrokes("end backspace");
    assert!(!shown(cx, "vault-delete-vault-yes"));
    cx.simulate_input("t");
    assert!(shown(cx, "vault-delete-vault-yes"));

    // The action is chosen: it is the stop after the name, and Enter on it
    // is the choice.
    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "vault-delete-vault-yes"));
    cx.simulate_keystrokes("enter");
    assert_eq!(
        *events.borrow(),
        [VaultPageEvent::DeleteVaultRequested {
            proof: VaultProof::Master {
                master: secret(MASTER),
            },
            name: VAULT.to_owned(),
        }]
    );
    assert_eq!(typed_all(&page, cx), Typed::default());
    assert!(shown(cx, "vault-working") && !shown(cx, "vault-delete-vault-yes"));
    // The page deleted nothing itself.
    assert_eq!(state(&page, cx), "The vault is open.");
    assert_eq!(lines(&page, cx).len(), 4);

    // The core does not accept the proof, or says the name is another
    // one: each said at its field, and nothing deleted.
    refuse(&page, cx, VaultRefusal::WrongProof);
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("This is not the master password of the vault. Nothing was changed.")
    );
    let field = bounds(cx, "vault-proof-master");
    assert!(above(field, bounds(cx, "vault-problem")));
    assert!(above(
        bounds(cx, "vault-problem"),
        bounds(cx, "vault-delete-name")
    ));
    refuse(&page, cx, VaultRefusal::WrongName);
    assert_eq!(
        problem(&page, cx).as_deref(),
        Some("The vault has another name than the one typed. Nothing was deleted.")
    );
    let field = bounds(cx, "vault-delete-name-field");
    assert!(above(field, bounds(cx, "vault-problem")));
    assert!(!shown(cx, "vault-delete-vault-yes"), "the fields are empty");

    // The answer that keeps leaves the form and deletes nothing.
    click(cx, "vault-delete-vault-no");
    assert!(!shown(cx, "vault-form-delete") && shown(cx, "vault-delete-section"));
    assert_eq!(events.borrow().len(), 1);
    assert!(outlined(cx, "vault-delete-vault"));

    // Once more, and this time the core deletes the vault. The owner says
    // that there is none any more, and the page says what was done.
    cx.simulate_keystrokes("enter");
    cx.simulate_input(MASTER);
    type_into(cx, "vault-delete-name-field", VAULT);
    click(cx, "vault-delete-vault-yes");
    assert_eq!(events.borrow().len(), 2);
    set(&page, cx, not_set_up());
    assert_eq!(state(&page, cx), "There is no vault yet.");
    assert_eq!(
        done(&page, cx).as_deref(),
        Some(
            "The vault is deleted. Its key is gone, so nothing that was in it can be opened any \
             more."
        )
    );
    assert!(shown(cx, "vault-done") && shown(cx, "vault-set-up"));
    assert!(!shown(cx, "vault-form-delete") && !shown(cx, "vault-ways"));
    assert_eq!(typed_all(&page, cx), Typed::default());
}

#[gpui::test]
fn the_page_says_how_many_secrets_are_lost_with_the_vault_and_where_it_is(cx: &mut TestAppContext) {
    // A locked vault can be deleted as well: the proof is what counts.
    let (page, cx, events) = open(cx, locked_with(vec![master_way()], None));
    click(cx, "vault-delete-vault");
    assert!(shown(cx, "vault-form-delete") && !shown(cx, "vault-master"));
    assert!(shown(cx, "vault-delete-loses"));
    assert_eq!(view_of(&page, cx).kept.len(), 4);

    // The name is shown as it has to be typed, and the directory as given:
    // literal, and never cut short.
    let name = bounds(cx, "vault-delete-name");
    assert!(above(name, bounds(cx, "vault-delete-name-field")));
    let by_hand = bounds(cx, "vault-delete-by-hand");
    assert!(inside(by_hand, bounds(cx, "vault-main")));
    let long = PathBuf::from(format!("/home/someone/{}/vault", "deep/".repeat(40)));
    let view = VaultView {
        directory: Some(long),
        ..view_of(&page, cx)
    };
    set(&page, cx, view);
    assert!(shown(cx, "vault-form-delete"), "the form stays");
    assert!(bounds(cx, "vault-delete-by-hand").size.height > by_hand.size.height);
    assert!(inside(
        bounds(cx, "vault-delete-by-hand"),
        bounds(cx, "vault-main")
    ));

    // A vault that keeps nothing is deleted with the same care.
    click(cx, "vault-delete-vault-no");
    set(
        &page,
        cx,
        with_ways(
            in_state(VaultStatus::Locked, Vec::new()),
            vec![master_way()],
            None,
        ),
    );
    click(cx, "vault-delete-vault");
    assert!(shown(cx, "vault-delete-loses") && !shown(cx, "vault-delete-vault-yes"));
    type_into(cx, "vault-proof-master", MASTER);
    type_into(cx, "vault-delete-name-field", VAULT);
    click(cx, "vault-delete-vault-yes");
    assert_eq!(
        *events.borrow(),
        [VaultPageEvent::DeleteVaultRequested {
            proof: VaultProof::Master {
                master: secret(MASTER),
            },
            name: VAULT.to_owned(),
        }]
    );
}

// Forms as a whole.

/// The actions that open a form.
const OPENERS: [&str; 5] = [
    "vault-change-password",
    "vault-way-remove-0",
    "vault-way-remove-1",
    "vault-add-key",
    "vault-delete-vault",
];

#[gpui::test]
fn the_page_shows_one_form_at_a_time(cx: &mut TestAppContext) {
    // Three ways: each of the first two may be removed, so every opener is
    // there.
    let ways = vec![master_way(), desk_key(), spare_key()];
    let (page, cx, events) = open(cx, open_with(ways, Some(READY)));
    for opener in OPENERS {
        assert!(shown(cx, opener), "{opener}");
    }

    // While a form is open, nothing else opens one: the lists are there to
    // be read, and what can be done is in the form.
    let forms = [
        ("vault-change-password", "vault-form-change", "vault-cancel"),
        ("vault-way-remove-1", "vault-form-remove", "vault-remove-no"),
        ("vault-add-key", "vault-form-add-key", "vault-cancel"),
        (
            "vault-delete-vault",
            "vault-form-delete",
            "vault-delete-vault-no",
        ),
    ];
    let titles = forms.map(|(_, title, _)| title);
    for (opener, title, leave) in forms {
        click(cx, opener);
        // A form that needs the key asks it first; the key answers.
        if shown(cx, "vault-key-asking") {
            key_answers(&page, cx, READY);
        }
        for other in titles {
            assert_eq!(shown(cx, other), other == title, "{opener}: {other}");
        }
        for other in OPENERS {
            assert!(!shown(cx, other), "{opener}: {other}");
        }
        for part in ["vault-way-0", "vault-way-1", "vault-row-0", "vault-row-3"] {
            assert!(shown(cx, part), "{opener}: {part}");
        }
        // The form stands right under the state of the vault, at the top
        // of the main part, wherever it was opened from.
        let main = bounds(cx, "vault-main");
        let head = bounds(cx, title);
        assert!(above(bounds(cx, "vault-state"), head), "{opener}");
        assert!(
            head.top() - main.top() <= px(4. * ROW_HEIGHT),
            "{opener}: {head:?}"
        );
        // Leaving it brings the actions back.
        click(cx, leave);
        assert!(!shown(cx, title), "{opener}");
        for other in OPENERS {
            assert!(shown(cx, other), "{opener}: {other}");
        }
    }
    // The form that adds a key asked the key; nothing else was asked of
    // anybody.
    assert_eq!(*events.borrow(), asked_the_key(1));

    // A secret can still be deleted beside an open form, and what is typed
    // in the form is no part of that.
    click(cx, "vault-change-password");
    type_into(cx, "vault-old", "abc");
    click(cx, "vault-delete-0");
    click(cx, "vault-delete-yes-0");
    assert_eq!(
        events.borrow().last(),
        Some(&VaultPageEvent::ForgetRequested {
            profile: "p-build".to_owned(),
            slot: SecretSlot::Login,
        })
    );
    assert!(shown(cx, "vault-form-change"));
    assert_eq!(typed_all(&page, cx).master, 3);
}

#[gpui::test]
fn what_was_typed_in_a_form_is_gone_when_the_form_is_left(cx: &mut TestAppContext) {
    let ways = vec![master_way(), desk_key()];
    let (page, cx, events) = open(cx, open_with(ways.clone(), Some(READY)));
    let fill = |cx: &mut VisualTestContext| {
        type_into(cx, "vault-key-name", "Desk key");
        type_into(cx, "vault-proof-master", MASTER);
        type_into(cx, "vault-pin", PIN);
    };
    let filled = Typed {
        name: "Desk key".len(),
        master: MASTER.len(),
        pin: PIN.len(),
        ..Typed::default()
    };

    // Left with its own action.
    click(cx, "vault-add-key");
    key_answers(&page, cx, READY);
    fill(&mut *cx);
    assert_eq!(typed_all(&page, cx), filled);
    click(cx, "vault-cancel");
    assert_eq!(typed_all(&page, cx), Typed::default());
    assert!(!shown(cx, "vault-form-add-key"));

    // Left with Escape: the form is left, not the page, and nothing was
    // sent. The keyboard is back on the action the form was opened from.
    click(cx, "vault-add-key");
    key_answers(&page, cx, READY);
    fill(&mut *cx);
    cx.simulate_keystrokes("escape");
    assert_eq!(typed_all(&page, cx), Typed::default());
    assert!(!shown(cx, "vault-form-add-key") && shown(cx, "vault-page"));
    assert!(outlined(cx, "vault-add-key"));
    assert_eq!(*events.borrow(), asked_the_key(2));
    // Opened again, it starts empty.
    cx.simulate_keystrokes("enter");
    key_answers(&page, cx, READY);
    assert!(shown(cx, "vault-form-add-key"));
    assert_eq!(typed_all(&page, cx), Typed::default());

    // Escape from an action of the form leaves the form as well, and a
    // second Escape leaves the page.
    fill(&mut *cx);
    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "vault-add-this-key"));
    cx.simulate_keystrokes("escape");
    assert!(!shown(cx, "vault-form-add-key"));
    assert_eq!(typed_all(&page, cx), Typed::default());
    assert_eq!(*events.borrow(), asked_the_key(3));
    cx.simulate_keystrokes("escape");
    assert_eq!(events.borrow().len(), 4);
    assert_eq!(events.borrow().last(), Some(&VaultPageEvent::Closed));

    // Left with the way back to the panes.
    click(cx, "vault-add-key");
    key_answers(&page, cx, READY);
    fill(&mut *cx);
    click(cx, "vault-back");
    assert_eq!(events.borrow().last(), Some(&VaultPageEvent::Closed));
    assert_eq!(typed_all(&page, cx), Typed::default());
    assert!(!shown(cx, "vault-form-add-key"), "not there on coming back");

    // Left because the vault is in another state: it was locked under the
    // form.
    click(cx, "vault-add-key");
    key_answers(&page, cx, READY);
    fill(&mut *cx);
    set(&page, cx, locked_with(ways.clone(), Some(READY)));
    assert!(!shown(cx, "vault-form-add-key"));
    assert_eq!(typed_all(&page, cx), Typed::default());
    assert_eq!(done(&page, cx), None, "nothing was done");

    // The owner looks anew and nothing is different: the form stays with
    // what it holds.
    set(&page, cx, open_with(ways.clone(), Some(READY)));
    click(cx, "vault-change-password");
    type_into(cx, "vault-old", MASTER);
    set(&page, cx, open_with(ways, Some(READY)));
    assert!(shown(cx, "vault-form-change"));
    assert_eq!(typed_all(&page, cx).master, MASTER.len());
    assert_eq!(done(&page, cx), None);
}

// The keyboard and the ways.

#[gpui::test]
fn tab_walks_the_ways_of_a_locked_and_of_an_open_vault_in_the_order_they_are_read(
    cx: &mut TestAppContext,
) {
    let ways = vec![master_way(), desk_key()];
    let (page, cx, events) = open(cx, locked_with(ways.clone(), Some(READY)));

    // The field first, as ever.
    cx.focus(&page);
    cx.simulate_input("abc");
    assert_eq!(typed(&page, cx), [3, 0]);
    // Then the action behind it, the actions of the ways, those of the
    // secrets, the one that deletes the vault, and round to the band.
    let stops = [
        "vault-unlock",
        "vault-change-password",
        "vault-way-open-1",
        "vault-delete-0",
        "vault-delete-1",
        "vault-delete-2",
        "vault-delete-3",
        "vault-delete-vault",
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

    // An open vault: the keyboard arrives on the way back, and on nothing
    // that changes something.
    set(&page, cx, open_with(ways, Some(READY)));
    cx.focus(&page);
    assert!(outlined(cx, "vault-back"));
    // The master password cannot be removed here: the key alone would be
    // left. Only the key has an action that removes.
    let stops = [
        "vault-change-password",
        "vault-way-remove-1",
        "vault-add-key",
        "vault-delete-0",
        "vault-delete-1",
        "vault-delete-2",
        "vault-delete-3",
        // Export and import, before what deletes.
        "vault-export",
        "vault-import",
        "vault-delete-vault",
        "vault-lock",
        "vault-back",
    ];
    for stop in stops {
        cx.simulate_keystrokes("tab");
        assert!(outlined(cx, stop), "{stop}");
        for other in stops {
            if other != stop {
                assert!(!outlined(cx, other), "{other} while on {stop}");
            }
        }
    }
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
}

#[gpui::test]
fn tab_walks_a_form_in_the_order_it_is_read(cx: &mut TestAppContext) {
    let ways = vec![master_way(), desk_key()];
    let (page, cx, events) = open(cx, open_with(ways, Some(FEW)));
    click(cx, "vault-add-key");
    key_answers(&page, cx, FEW);

    // The keyboard starts in the first field of the form, then goes down
    // the form: the proof, the PIN, the extra yes, the action, the way
    // out. What a field holds is selected when Tab comes to it. (Since 29
    // December 2026 what to prove with is chosen before the field of the
    // proof: the master password, or the key that is a way in.)
    cx.simulate_input("ab");
    for choice in ["vault-proof-by-master", "vault-proof-key-0"] {
        cx.simulate_keystrokes("tab");
        assert!(outlined(cx, choice), "{choice}");
    }
    cx.simulate_keystrokes("tab");
    cx.simulate_input("cde");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("fghi");
    assert_eq!(
        typed_all(&page, cx),
        Typed {
            name: 2,
            master: 3,
            pin: 4,
            ..Typed::default()
        }
    );
    let stops = [
        "vault-yes",
        "vault-add-this-key",
        "vault-cancel",
        // Under the form the lists: the ways offer nothing while a form
        // is open, the secrets can be deleted.
        "vault-delete-0",
    ];
    for stop in stops {
        cx.simulate_keystrokes("tab");
        assert!(outlined(cx, stop), "{stop}");
    }
    for stop in stops.iter().rev().skip(1) {
        cx.simulate_keystrokes("shift-tab");
        assert!(outlined(cx, stop), "{stop}");
    }
    // Back up the form, and from its first field to the band.
    cx.simulate_keystrokes("shift-tab");
    cx.simulate_input("z");
    assert_eq!(typed_all(&page, cx).pin, 1, "what it held was selected");
    cx.simulate_keystrokes("shift-tab");
    for choice in ["vault-proof-key-0", "vault-proof-by-master"] {
        cx.simulate_keystrokes("shift-tab");
        assert!(outlined(cx, choice), "{choice}");
    }
    cx.simulate_keystrokes("shift-tab shift-tab");
    assert!(outlined(cx, "vault-back"));
    cx.simulate_keystrokes("shift-tab");
    assert!(outlined(cx, "vault-lock"));
    // Nothing was sent on the way, and the yes was not chosen by passing.
    assert!(!says_yes(&page, cx));
    assert_eq!(*events.borrow(), asked_the_key(1));

    // The form that deletes: the proof, the name, then the answers. The
    // action that deletes is a stop only once it is there.
    click(cx, "vault-cancel");
    click(cx, "vault-delete-vault");
    cx.simulate_input(MASTER);
    cx.simulate_keystrokes("tab");
    cx.simulate_input("vaul");
    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "vault-delete-vault-no"));
    cx.simulate_keystrokes("shift-tab");
    cx.simulate_input(VAULT);
    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "vault-delete-vault-yes"));
    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "vault-delete-vault-no"));
    assert_eq!(*events.borrow(), asked_the_key(1));
}

#[gpui::test]
fn the_keys_do_not_scroll_while_a_field_of_a_form_has_the_keyboard(cx: &mut TestAppContext) {
    let view = with_ways(
        in_state(VaultStatus::Unlocked, many(40)),
        vec![master_way()],
        Some(READY),
    );
    let (page, cx, _events) = open(cx, view);
    cx.simulate_resize(size(px(WIDE), px(LOW)));
    let room = bounds(cx, "vault-main");

    // The action that deletes the vault is the last thing of the main
    // part, far below the fold.
    cx.focus(&page);
    cx.simulate_keystrokes("end");
    let opener = bounds(cx, "vault-delete-vault");
    assert!(within(opener, room), "{opener:?} in {room:?}");

    // Its form opens at the top, where the state of the vault is: the
    // main part is there again, and the keyboard is in the first field.
    click(cx, "vault-delete-vault");
    let top = bounds(cx, "vault-state");
    assert!(within(top, room), "{top:?} in {room:?}");
    assert!(within(bounds(cx, "vault-form-delete"), room));
    cx.simulate_input("ab");
    assert_eq!(typed_all(&page, cx).master, 2);
    // Nothing moves the page under what is being typed.
    cx.simulate_keystrokes("down pagedown up pageup");
    assert_eq!(bounds(cx, "vault-state"), top);
    // A stop of the form that is out of view is brought into view when
    // the keyboard comes to it.
    cx.simulate_keystrokes("tab tab");
    let keep = bounds(cx, "vault-delete-vault-no");
    assert!(outlined(cx, "vault-delete-vault-no"));
    assert!(within(keep, room), "{keep:?} in {room:?}");
}

// What the forms paint.

/// Everything the page can show that has a name, in every state and form.
const NAMED: [&str; 88] = [
    "vault-state",
    "vault-done",
    "vault-intro",
    "vault-master",
    "vault-rule",
    "vault-master-again",
    "vault-set-up",
    "vault-unlock",
    "vault-working",
    "vault-problem",
    "vault-kept",
    "vault-columns",
    "vault-row-0",
    "vault-delete-0",
    "vault-empty",
    "vault-ways",
    "vault-ways-columns",
    "vault-way-0",
    "vault-way-1",
    "vault-way-2",
    "vault-way-name-1",
    "vault-change-password",
    "vault-way-open-1",
    "vault-way-remove-0",
    "vault-way-remove-1",
    "vault-add-key",
    "vault-keys-unavailable",
    "vault-delete-section",
    "vault-delete-about",
    "vault-delete-vault",
    "vault-delete-by-hand",
    "vault-form-key-unlock",
    "vault-form-add-key",
    "vault-form-remove",
    "vault-form-change",
    "vault-form-delete",
    "vault-form-way",
    "vault-why-proof",
    "vault-key-name",
    "vault-proof-master",
    "vault-proof-key-0",
    "vault-proof-key-1",
    "vault-proof-pin",
    "vault-pin",
    "vault-old",
    "vault-new",
    "vault-new-again",
    "vault-key-asking",
    "vault-key-none",
    "vault-key-look",
    "vault-tries",
    "vault-few-tries",
    "vault-reserve",
    "vault-yes",
    "vault-two-touches",
    "vault-touch",
    "vault-touch-steps",
    "vault-touch-count",
    "vault-pin-kept-nowhere",
    "vault-proof-pin-kept-nowhere",
    "vault-remove-question",
    "vault-old-copies",
    // After the audit of the vault of 25 December 2026.
    "vault-new-key-renews",
    "vault-new-key-ssh-keys",
    "vault-swap",
    "vault-key-memory",
    "vault-keys-without-pin",
    "vault-keys-pin-changed",
    "vault-ways-changed",
    "vault-keys-pin-claimed",
    "vault-third-touch",
    "vault-record-orphaned",
    "vault-record-key-anew",
    "vault-record-anew-does",
    "vault-form-record-key-anew",
    "vault-record-set-aside",
    "vault-ways-stand",
    "vault-ways-confirm",
    "vault-new-key-gives-up",
    "vault-marks-unreadable",
    "vault-delete-loses",
    "vault-delete-name",
    "vault-delete-name-field",
    "vault-delete-not-yet",
    "vault-delete-vault-no",
    // The keys that answer in a form.
    "vault-keys-waiting",
    "vault-new-key-ask-0",
    "vault-answer-not-here",
];

/// Clicks something that may be outside what the window shows: the wheel
/// is turned over the main part until the thing stands in its middle. (In
/// a wide window the action that deletes the vault ends the main part; in
/// a narrow one the notes follow it, so the end of the page is not where
/// it stands.)
fn click_at_the_end(page: &Entity<VaultPage>, cx: &mut VisualTestContext, selector: &str) {
    bring_into_view(page, cx, selector);
    click(cx, selector);
}

fn bring_into_view(page: &Entity<VaultPage>, cx: &mut VisualTestContext, selector: &str) {
    cx.focus(page);
    let main = bounds(cx, "vault-main");
    let down = bounds(cx, selector).center().y - main.center().y;
    cx.simulate_event(gpui::ScrollEvent {
        position: main.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), -down)),
        ..Default::default()
    });
    cx.run_until_parked();
    let now = bounds(cx, selector);
    assert!(
        now.top() >= main.top() && now.bottom() <= main.bottom(),
        "{selector} is not in view: {now:?} in {main:?}"
    );
}

/// Holds that nothing with a name is painted to the left or to the right
/// of the main part, and returns how many named things there were. (What
/// is above or below it is out of view and scrolled to.)
fn assert_inside_the_main_part(cx: &mut VisualTestContext, what: &str) -> usize {
    let main = bounds(cx, "vault-main");
    let page = bounds(cx, "vault-page");
    assert!(inside(main, page), "{what}: {main:?} in {page:?}");
    let mut found = 0;
    for part in NAMED {
        if let Some(painted) = bounds_if_any(cx, part) {
            found += 1;
            assert!(
                painted.left() >= main.left() && painted.right() <= main.right(),
                "{what}: {part} at {painted:?} in {main:?}"
            );
        }
    }
    found
}

#[gpui::test]
fn nothing_of_the_ways_is_painted_outside_the_page_in_a_small_and_in_a_large_window(
    cx: &mut TestAppContext,
) {
    let long = "A key with a name that goes on and on and on ".repeat(2);
    let unbroken = "k".repeat(100);
    let ways = || {
        vec![
            master_way(),
            key_way(DESK, &long),
            key_way(SPARE, &unbroken),
        ]
    };
    // Three keys: with two, neither could be removed.
    let keys = || {
        vec![
            key_way(DESK, &long),
            key_way(SPARE, &unbroken),
            key_way("w-key-third", "Third key"),
        ]
    };
    let reserve = KeyStatus::Ready {
        tries: 3,
        sends: KeySends::NotReserve,
    };
    let (page, cx, _events) = open(cx, VaultView::default());

    for (width, height) in [(1000., 650.), (1700., 900.)] {
        cx.simulate_resize(size(px(width), px(height)));
        assert_eq!(shown(cx, "vault-rail"), width >= WIDE_FROM, "{width}");
        let mut seen = 0;

        // A locked vault with its ways, and the form that opens it with a
        // key: while the key is asked, with few tries, at the reserve,
        // without a key, and while it waits for the touch.
        set(&page, cx, VaultView::default());
        set(&page, cx, locked_with(ways(), Some(FEW)));
        seen += assert_inside_the_main_part(cx, "locked");
        click(cx, "vault-way-open-1");
        seen += assert_inside_the_main_part(cx, "asking the key");
        key_answers(&page, cx, FEW);
        seen += assert_inside_the_main_part(cx, "few tries");
        click(cx, "vault-open-with-key");
        seen += assert_inside_the_main_part(cx, "no yes");
        key_answers(&page, cx, reserve);
        seen += assert_inside_the_main_part(cx, "the reserve");
        key_answers(&page, cx, KeyStatus::NoKey);
        seen += assert_inside_the_main_part(cx, "no key");
        key_answers(&page, cx, READY);
        type_into(cx, "vault-pin", PIN);
        click(cx, "vault-open-with-key");
        seen += assert_inside_the_main_part(cx, "touch");
        refuse(
            &page,
            cx,
            VaultRefusal::KeyRefused {
                why: KeyRefusal::Locked,
                tries: Some(0),
            },
        );
        seen += assert_inside_the_main_part(cx, "the key is locked");
        click(cx, "vault-cancel");

        // The form that changes the master password, with a problem.
        click(cx, "vault-change-password");
        click(cx, "vault-change");
        seen += assert_inside_the_main_part(cx, "change");
        click(cx, "vault-cancel");

        // An open vault, and the forms that add, remove and delete.
        set(&page, cx, open_with(ways(), Some(FEW)));
        seen += assert_inside_the_main_part(cx, "open");
        click(cx, "vault-add-key");
        key_answers(&page, cx, FEW);
        click(cx, "vault-add-this-key");
        seen += assert_inside_the_main_part(cx, "add");
        // The texts of the page are longer than this window is high: each is
        // scrolled to, as the user would.
        click_at_the_end(&page, cx, "vault-cancel");
        click_at_the_end(&page, cx, "vault-way-remove-1");
        bring_into_view(&page, cx, "vault-proof-master");
        type_into(cx, "vault-proof-master", MASTER);
        click_at_the_end(&page, cx, "vault-remove-yes");
        refuse(&page, cx, VaultRefusal::TooFewWays);
        seen += assert_inside_the_main_part(cx, "remove");
        click_at_the_end(&page, cx, "vault-remove-no");
        click_at_the_end(&page, cx, "vault-delete-vault");
        seen += assert_inside_the_main_part(cx, "delete");
        bring_into_view(&page, cx, "vault-proof-master");
        type_into(cx, "vault-proof-master", MASTER);
        bring_into_view(&page, cx, "vault-delete-name-field");
        type_into(cx, "vault-delete-name-field", VAULT);
        assert!(shown(cx, "vault-delete-vault-yes"));
        let yes = bounds(cx, "vault-delete-vault-yes");
        let main = bounds(cx, "vault-main");
        assert!(yes.left() >= main.left() && yes.right() <= main.right());
        seen += assert_inside_the_main_part(cx, "delete, ready");
        click_at_the_end(&page, cx, "vault-delete-vault-no");

        // A vault with keys only: the proof is a key that is chosen.
        set(&page, cx, VaultView::default());
        set(&page, cx, open_with(keys(), Some(READY)));
        click_at_the_end(&page, cx, "vault-way-remove-0");
        key_answers(&page, cx, FEW);
        seen += assert_inside_the_main_part(cx, "proof by a key");
        click_at_the_end(&page, cx, "vault-remove-no");

        // A run that cannot talk to hardware keys.
        set(&page, cx, open_with(ways(), Some(KeyStatus::Unavailable)));
        seen += assert_inside_the_main_part(cx, "no hardware keys");
        assert!(seen > 150, "{width}: only {seen} things were looked at");
    }
}

#[gpui::test]
fn the_ways_and_the_forms_paint_no_large_area(cx: &mut TestAppContext) {
    let ways = vec![master_way(), desk_key()];
    let (page, cx, _events) = open(cx, locked_with(ways.clone(), Some(FEW)));
    assert_no_background(cx);

    // Neither the large number nor the bar beside it is an area.
    click(cx, "vault-way-open-1");
    assert_no_background(cx);
    key_answers(&page, cx, FEW);
    assert!(shown(cx, "vault-tries") && shown(cx, "vault-yes"));
    assert_no_background(cx);
    type_into(cx, "vault-pin", PIN);
    click(cx, "vault-open-with-key");
    assert!(shown(cx, "vault-problem"));
    assert_no_background(cx);
    click(cx, "vault-yes");
    click(cx, "vault-open-with-key");
    assert!(shown(cx, "vault-touch"));
    assert_no_background(cx);

    set(&page, cx, open_with(ways, Some(READY)));
    assert_no_background(cx);
    for (opener, leave) in [
        ("vault-change-password", "vault-cancel"),
        ("vault-way-remove-1", "vault-remove-no"),
        ("vault-delete-vault", "vault-delete-vault-no"),
    ] {
        click(cx, opener);
        assert_no_background(cx);
        click(cx, leave);
    }

    // Nor in a narrow window, where the notes follow the content.
    make_narrow(cx);
    click(cx, "vault-add-key");
    key_answers(&page, cx, READY);
    assert!(shown(cx, "vault-pin") && !shown(cx, "vault-rail"));
    assert_no_background(cx);
}

#[gpui::test]
fn the_notes_say_what_a_way_in_is_and_how_a_hardware_key_is_kept_from_locking(
    cx: &mut TestAppContext,
) {
    let (_page, cx, _events) = open(cx, open_with(vec![master_way()], Some(READY)));

    // Two notes more, between what the master password is and where the
    // vault is kept.
    let rail = bounds(cx, "vault-rail");
    for note in ["vault-note-ways", "vault-note-keys"] {
        assert!(inside(bounds(cx, note), rail), "{note}");
    }
    assert_in_order(
        cx,
        &[
            "vault-note-master",
            "vault-note-ways",
            "vault-note-keys",
            "vault-directory",
        ],
    );

    // What they promise is what the core does, and no more.
    let ways = mimir_ui::text("vault.note_ways", "en");
    for part in [
        "opens the vault on its own",
        "removed on its own",
        "a master password, or at least two entries for hardware keys",
        "only where Mimir knows these to be different devices",
        "asked first whether it is one of the others",
        "asks for a way in once more",
    ] {
        assert!(ways.contains(part), "{part}: {ways}");
    }
    let ways = mimir_ui::text("vault.note_ways", "de");
    for part in [
        "öffnet den Tresor für sich",
        "für sich entfernen",
        "ein Master-Passwort oder mindestens zwei Einträge für Hardware-Schlüssel",
        "nur, wenn Mimir weiß, dass es verschiedene Geräte sind",
        "ob er einer der anderen ist",
        "noch einmal einen Zugang",
    ] {
        assert!(ways.contains(part), "{part}: {ways}");
    }
    let keys = mimir_ui::text("vault.note_keys", "en");
    for part in [
        "PIN is typed and it is touched",
        "reads the count before every attempt",
        "sends no PIN when only a reserve is left",
        "keeps no PIN",
        "never sends one again that the key refused as wrong",
    ] {
        assert!(keys.contains(part), "{part}: {keys}");
    }
    let keys = mimir_ui::text("vault.note_keys", "de");
    for part in [
        "PIN getippt und er berührt wird",
        "liest Mimir vor jedem Versuch",
        "sendet keine PIN, wenn nur noch eine Reserve übrig ist",
        "merkt sich keine PIN",
        "sendet keine noch einmal, die der Schlüssel als falsch abgelehnt hat",
    ] {
        assert!(keys.contains(part), "{part}: {keys}");
    }
    for key in ["vault.note_ways", "vault.note_keys"] {
        let english = mimir_ui::text(key, "en").to_lowercase();
        for word in ["wipe", "erase", "guarantee", "unbreakable", "military"] {
            assert!(!english.contains(word), "{key}, {word}: {english}");
        }
    }
}

// Export and import (`docs/SPEC.md`, "Export und Import").

/// What the export of the tests is called. A path is no secret.
const EXPORT_FILE: &str = "/home/someone/backup.mimir-export";
const PASSPHRASE: &str = "not-a-real-export-passphrase";

fn show_import(page: &Entity<VaultPage>, cx: &mut VisualTestContext, holds: ImportHolds) {
    page.update(cx, |page, cx| page.show_import(holds, cx));
}

fn chosen(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> Vec<String> {
    page.read_with(cx, |page, _| page.chosen_to_replace())
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[gpui::test]
fn export_and_import_are_offered_for_an_open_vault_whose_ways_are_known(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, open_with(vec![master_way()], Some(READY)));
    assert_in_order(
        cx,
        &[
            "vault-kept",
            "vault-transfer-section",
            "vault-export",
            "vault-delete-section",
        ],
    );
    assert!(shown(cx, "vault-import"));

    // A locked vault says how to get there, and offers neither.
    set(&page, cx, locked_with(vec![master_way()], Some(READY)));
    assert!(shown(cx, "vault-transfer-about"));
    assert!(!shown(cx, "vault-export") && !shown(cx, "vault-import"));
    // Where the core has named no way in, nothing of it is there.
    set(&page, cx, VaultView::default());
    set(&page, cx, unlocked());
    assert!(!shown(cx, "vault-transfer-section"));
    // Where no way in can be proved in this run, there is no export; an
    // import asks for no proof.
    set(&page, cx, VaultView::default());
    set(
        &page,
        cx,
        open_with(vec![desk_key(), spare_key()], Some(KeyStatus::Unavailable)),
    );
    assert!(!shown(cx, "vault-export") && shown(cx, "vault-import"));
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
}

#[gpui::test]
fn an_export_asks_for_a_new_file_a_passphrase_twice_and_a_way_in_before_anything_leaves(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx, open_with(vec![master_way(), desk_key()], Some(READY)));
    click(cx, "vault-export");
    assert!(shown(cx, "vault-form-export"));
    // What goes and what does not is said before anything is typed.
    assert_in_order(
        cx,
        &[
            "vault-form-export",
            "vault-export-what",
            "vault-export-ways",
            "vault-file",
            "vault-passphrase",
            "vault-passphrase-rule",
            "vault-passphrase-again",
            "vault-proof-master",
            "vault-export-yes",
        ],
    );
    assert!(!shown(cx, "vault-transfer-section"));

    // Each thing that is missing is said at its field, and nothing leaves.
    click(cx, "vault-export-yes");
    assert_eq!(
        problem(&page, cx),
        Some(mimir_ui::text("vault.problem_file_empty", "en"))
    );
    type_into(cx, "vault-file", EXPORT_FILE);
    type_into(cx, "vault-passphrase", SHORT);
    type_into(cx, "vault-passphrase-again", SHORT);
    click(cx, "vault-export-yes");
    assert_eq!(
        problem(&page, cx),
        Some(with_count("vault.problem_passphrase_short"))
    );
    type_into(cx, "vault-passphrase", PASSPHRASE);
    type_into(cx, "vault-passphrase-again", OTHER);
    click(cx, "vault-export-yes");
    assert_eq!(
        problem(&page, cx),
        Some(mimir_ui::text("vault.problem_passphrase_differ", "en"))
    );
    type_into(cx, "vault-passphrase-again", PASSPHRASE);
    click(cx, "vault-export-yes");
    assert_eq!(
        problem(&page, cx),
        Some(mimir_ui::text("vault.problem_empty", "en")),
        "the way in once more"
    );
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());

    type_into(cx, "vault-proof-master", MASTER);
    click(cx, "vault-export-yes");
    assert_eq!(
        *events.borrow(),
        [VaultPageEvent::ExportRequested {
            proof: VaultProof::Master {
                master: secret(MASTER)
            },
            file: EXPORT_FILE.to_owned(),
            passphrase: secret(PASSPHRASE),
        }]
    );
    // What was typed in secret is gone; the path stays to be corrected.
    assert_eq!(
        typed_all(&page, cx),
        Typed {
            name: EXPORT_FILE.len(),
            ..Typed::default()
        }
    );
    let printed = format!("{:?}", events.borrow());
    assert!(
        !printed.contains(PASSPHRASE) && !printed.contains(MASTER),
        "{printed}"
    );

    // A place the core does not write to is said at the path.
    refuse(&page, cx, VaultRefusal::NoPlace);
    assert_eq!(
        problem(&page, cx),
        Some(mimir_ui::text("vault.export_no_place", "en"))
    );
    let file = bounds(cx, "vault-file");
    let said = bounds(cx, "vault-problem");
    assert!(above(file, said) && above(said, bounds(cx, "vault-passphrase")));

    // Written: the form is done, and the page says how many went.
    page.update(cx, |page, cx| page.exported(3, cx));
    assert!(!shown(cx, "vault-form-export"));
    assert_eq!(done(&page, cx), Some(counted("vault.done_exported", 3)));
    assert_eq!(typed_all(&page, cx), Typed::default());
}

#[gpui::test]
fn an_import_shows_what_the_file_holds_and_replaces_only_the_conflicts_chosen_one_by_one(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx, open_with(vec![master_way()], Some(READY)));
    click(cx, "vault-import");
    assert!(shown(cx, "vault-form-import"));
    assert!(
        !shown(cx, "vault-proof-master"),
        "an import asks for no proof"
    );

    click(cx, "vault-import-read");
    assert_eq!(
        problem(&page, cx),
        Some(mimir_ui::text("vault.problem_file_empty", "en"))
    );
    type_into(cx, "vault-file", EXPORT_FILE);
    click(cx, "vault-import-read");
    assert_eq!(
        problem(&page, cx),
        Some(mimir_ui::text("vault.problem_passphrase_empty", "en"))
    );
    type_into(cx, "vault-passphrase", PASSPHRASE);
    click(cx, "vault-import-read");
    // Reading changes nothing: it only asks what the file holds.
    assert_eq!(
        *events.borrow(),
        [VaultPageEvent::ImportReadRequested {
            file: EXPORT_FILE.to_owned(),
            passphrase: secret(PASSPHRASE),
        }]
    );

    let holds = ImportHolds {
        new: names(&["ssh/p-new/login"]),
        same: names(&["ssh/p-build/login"]),
        conflicts: names(&["ssh/p-lab/login", "ssh/p-lab/jump"]),
    };
    show_import(&page, cx, holds);
    // What it holds, by name; the path it was read from, no more a field.
    assert!(!shown(cx, "vault-file") && shown(cx, "vault-import-file"));
    assert_in_order(
        cx,
        &[
            "vault-import-file",
            "vault-import-sum",
            "vault-import-new",
            "vault-conflict-0",
            "vault-conflict-1",
            "vault-import-again",
            "vault-passphrase",
            "vault-import-yes",
        ],
    );
    // Nothing is chosen for the user: every conflict stays as it is.
    assert!(chosen(&page, cx).is_empty());
    assert_eq!(typed_all(&page, cx), Typed::default());

    // A choice is made for one name and taken back by the user alone.
    click(cx, "vault-conflict-1");
    assert_eq!(chosen(&page, cx), names(&["ssh/p-lab/jump"]));
    click(cx, "vault-conflict-1");
    assert!(chosen(&page, cx).is_empty());
    click(cx, "vault-conflict-1");

    // Enter in the passphrase imports nothing: the action has to be chosen.
    type_into(cx, "vault-passphrase", PASSPHRASE);
    cx.simulate_keystrokes("enter");
    assert_eq!(events.borrow().len(), 1, "{:?}", events.borrow());
    assert!(outlined(cx, "vault-cancel"));

    click(cx, "vault-import-yes");
    assert_eq!(
        events.borrow().last(),
        Some(&VaultPageEvent::ImportRequested {
            file: EXPORT_FILE.to_owned(),
            passphrase: secret(PASSPHRASE),
            replace: names(&["ssh/p-lab/jump"]),
        })
    );
    let printed = format!("{:?}", events.borrow());
    assert!(!printed.contains(PASSPHRASE), "{printed}");

    page.update(cx, |page, cx| page.imported(1, 1, 1, 1, cx));
    assert!(!shown(cx, "vault-form-import"));
    let said = mimir_ui::text("vault.done_imported", "en")
        .replace("%{added}", "1")
        .replace("%{replaced}", "1")
        .replace("%{kept}", "1")
        .replace("%{same}", "1");
    assert_eq!(done(&page, cx), Some(said));
    assert!(chosen(&page, cx).is_empty());
}

#[test]
fn a_no_to_an_export_or_an_import_is_said_in_their_own_words() {
    let export = VaultPageEvent::ExportRequested {
        proof: VaultProof::Master {
            master: secret(MASTER),
        },
        file: EXPORT_FILE.to_owned(),
        passphrase: secret(PASSPHRASE),
    };
    assert_eq!(
        export.refusals().of(ErrorCode::WrongSecret),
        VaultRefusal::WrongProof
    );
    assert_eq!(
        export.refusals().of(ErrorCode::Invalid),
        VaultRefusal::NoPlace
    );
    let read = VaultPageEvent::ImportReadRequested {
        file: EXPORT_FILE.to_owned(),
        passphrase: secret(PASSPHRASE),
    };
    assert_eq!(
        read.refusals().of(ErrorCode::WrongSecret),
        VaultRefusal::WrongPassphrase
    );
    assert_eq!(
        read.refusals().of(ErrorCode::Invalid),
        VaultRefusal::NotAnExport
    );
    // Every text of export and import is there in both languages.
    for key in [
        "vault.export_no_place",
        "vault.import_wrong_passphrase",
        "vault.import_not_an_export",
        "vault.export_ways",
        "vault.note_transfer",
    ] {
        for locale in ["de", "en"] {
            let text = mimir_ui::text(key, locale);
            assert!(
                !text.is_empty() && !text.starts_with("vault."),
                "{key} {locale}"
            );
        }
    }
    // No promise beyond what the core does: there is no export in clear.
    assert!(mimir_ui::text("vault.export_what", "en").contains("no export in clear"));
    assert!(mimir_ui::text("vault.export_what", "de").contains("Klartext gibt es nicht"));
}

// What the vault keeps besides the secrets of profiles, and what an export
// takes along (`docs/BLOCKED.md`, "Vault-Export ohne SSH-Schlüssel").

/// Two SSH keys of Mimir: one in the vault, one on a hardware key.
fn kept_keys() -> Vec<KeptKey> {
    vec![
        KeptKey {
            name: "Laptop".to_owned(),
            kind: mimir_proto::ssh::SshKeyKind::VaultKey,
        },
        KeptKey {
            name: "Stick".to_owned(),
            kind: mimir_proto::ssh::SshKeyKind::HardwareKey {
                verify_required: true,
            },
        },
    ]
}

/// The rows of the list of SSH keys as the page shows them.
fn key_lines(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> Vec<KeyLine> {
    page.read_with(cx, |page, _| page.key_lines())
}

/// What the page says an export takes along, where it says so.
fn export_says(page: &Entity<VaultPage>, cx: &mut VisualTestContext) -> Option<String> {
    page.read_with(cx, |page, _| page.export_says())
}

#[gpui::test]
fn the_kept_secrets_name_the_ssh_keys_of_mimir_whose_secret_part_the_vault_keeps(
    cx: &mut TestAppContext,
) {
    // No secret of a profile, but the secret parts of two keys.
    let view = VaultView {
        ssh_keys: kept_keys(),
        ..in_state(VaultStatus::Locked, Vec::new())
    };
    let (page, cx, events) = open(cx, with_ways(view, vec![master_way()], Some(READY)));

    // The page does not say that nothing is kept: only that no secret of a
    // profile is, and then which keys it keeps.
    assert!(!shown(cx, "vault-empty"));
    assert_eq!(
        key_lines(&page, cx),
        [
            KeyLine {
                name: "Laptop".to_owned(),
                kind: mimir_ui::text("ssh_keys.kind_vault", "en"),
            },
            KeyLine {
                name: "Stick".to_owned(),
                kind: mimir_ui::text("ssh_keys.kind_hardware_pin", "en"),
            },
        ]
    );
    assert_in_order(
        cx,
        &[
            "vault-kept",
            "vault-empty-profiles",
            "vault-keys-columns",
            "vault-key-0",
            "vault-key-1",
            "vault-keys-kept",
        ],
    );
    assert!(inside(bounds(cx, "vault-key-1"), bounds(cx, "vault-main")));

    // Read only: a click on a key does nothing, and Tab does not stop there.
    let before_click = events.borrow().len();
    click(cx, "vault-key-0");
    click(cx, "vault-key-name-1");
    assert_eq!(events.borrow().len(), before_click, "{:?}", events.borrow());

    // One sentence says where their secret part is, that an export does not
    // take it along, and where a key is deleted.
    for (locale, parts) in [
        (
            "en",
            ["stays in this vault", "export does not take it", "page SSH"],
        ),
        (
            "de",
            [
                "bleibt in diesem Tresor",
                "Export nimmt ihn nicht mit",
                "Seite SSH",
            ],
        ),
    ] {
        let said = mimir_ui::text("vault.keys_kept", locale);
        for part in parts {
            assert!(said.contains(part), "{locale}: {said}");
        }
        let empty = mimir_ui::text("vault.empty_profiles", locale);
        assert_ne!(empty, mimir_ui::text("vault.empty", locale), "{locale}");
    }

    // With secrets of profiles, the keys stand under them.
    let view = VaultView {
        ssh_keys: kept_keys(),
        ..locked()
    };
    set(&page, cx, with_ways(view, vec![master_way()], Some(READY)));
    assert!(!shown(cx, "vault-empty") && !shown(cx, "vault-empty-profiles"));
    assert_in_order(
        cx,
        &[
            "vault-row-3",
            "vault-keys-columns",
            "vault-key-0",
            "vault-key-1",
            "vault-keys-kept",
        ],
    );

    // Without keys there is no word of them, and an empty vault says that
    // nothing is kept.
    set(
        &page,
        cx,
        with_ways(
            in_state(VaultStatus::Locked, Vec::new()),
            vec![master_way()],
            Some(READY),
        ),
    );
    assert!(key_lines(&page, cx).is_empty());
    assert!(shown(cx, "vault-empty") && !shown(cx, "vault-keys-kept"));
    assert!(!shown(cx, "vault-keys-columns") && !shown(cx, "vault-key-0"));

    // Without a vault there is no list at all.
    let view = VaultView {
        ssh_keys: kept_keys(),
        ..not_set_up()
    };
    set(&page, cx, view);
    assert!(key_lines(&page, cx).is_empty());
    assert!(!shown(cx, "vault-key-0"));
}

#[gpui::test]
fn a_new_list_of_ssh_keys_answers_nothing_the_page_asked_for(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, open_with(vec![master_way()], Some(READY)));
    click(cx, "vault-change-password");
    type_into(cx, "vault-old", MASTER);
    type_into(cx, "vault-new", OTHER);
    type_into(cx, "vault-new-again", OTHER);
    click(cx, "vault-change");
    assert!(matches!(
        events.borrow().last(),
        Some(VaultPageEvent::ChangePasswordRequested { .. })
    ));
    assert!(shown(cx, "vault-working"));

    // A key was made meanwhile: the list changes, and nothing else.
    page.update(cx, |page, cx| page.set_ssh_keys(kept_keys(), cx));
    assert_eq!(key_lines(&page, cx).len(), 2);
    assert!(shown(cx, "vault-form-change") && shown(cx, "vault-working"));
    assert_eq!(done(&page, cx), None);

    // The owner's answer comes after it: the form is done, the keys stay.
    let view = view_of(&page, cx);
    assert_eq!(view.ssh_keys, kept_keys());
    set(&page, cx, view);
    assert!(!shown(cx, "vault-form-change"));
    assert_eq!(
        done(&page, cx),
        Some(mimir_ui::text("vault.done_changed", "en"))
    );
    assert_eq!(key_lines(&page, cx).len(), 2);
}

#[gpui::test]
fn an_export_says_what_goes_for_one_secret_and_offers_nothing_for_none(cx: &mut TestAppContext) {
    // The words: one sentence for one secret, another for several, and for
    // none that an export would hold nothing. Each says that the secret
    // parts of SSH keys stay in the vault.
    assert_eq!(export_text(0), mimir_ui::text("vault.export_nothing", "en"));
    assert_eq!(
        export_text(1),
        mimir_ui::text("vault.export_what_one", "en")
    );
    assert_eq!(export_text(2), counted("vault.export_what", 2));
    for locale in ["en", "de"] {
        for key in [
            "vault.export_nothing",
            "vault.export_what_one",
            "vault.export_what",
        ] {
            let text = mimir_ui::text(key, locale);
            assert!(text.contains("SSH"), "{locale}, {key}: {text}");
        }
        let one = mimir_ui::text("vault.export_what_one", locale);
        assert!(
            !one.contains("%{count}") && !one.contains('1'),
            "{locale}: {one}"
        );
    }
    assert!(mimir_ui::text("vault.export_what_one", "en").contains("no export in clear"));
    assert!(mimir_ui::text("vault.export_what_one", "de").contains("Klartext gibt es nicht"));
    assert!(mimir_ui::text("vault.export_nothing", "en").contains("would hold nothing"));
    assert!(mimir_ui::text("vault.export_nothing", "de").contains("enthielte also nichts"));

    // One secret: the form says so in its own words.
    let one = VaultView {
        kept: vec![row("p-build", Some("Build server"), SecretSlot::Login)],
        ..unlocked()
    };
    let (page, cx, events) = open(cx, with_ways(one, vec![master_way()], Some(READY)));
    assert_eq!(export_says(&page, cx), None);
    click(cx, "vault-export");
    assert!(shown(cx, "vault-export-what") && shown(cx, "vault-export-yes"));
    assert_eq!(export_says(&page, cx), Some(export_text(1)));
    // Several: the number.
    set(
        &page,
        cx,
        with_ways(unlocked(), vec![master_way()], Some(READY)),
    );
    assert_eq!(export_says(&page, cx), Some(export_text(4)));
    click(cx, "vault-cancel");

    // None, though the vault keeps the secret parts of SSH keys: no export
    // is offered, and the section says why.
    let none = || {
        let view = VaultView {
            ssh_keys: kept_keys(),
            ..in_state(VaultStatus::Unlocked, Vec::new())
        };
        with_ways(view, vec![master_way()], Some(READY))
    };
    set(&page, cx, none());
    assert!(!shown(cx, "vault-export") && shown(cx, "vault-import"));
    assert!(shown(cx, "vault-export-nothing"));
    assert_eq!(export_says(&page, cx), Some(export_text(0)));
    assert_in_order(cx, &["vault-transfer-about", "vault-export-nothing"]);

    // The secrets of profiles go while the form is open: the form says that
    // nothing would go, and has nothing to send.
    set(
        &page,
        cx,
        with_ways(unlocked(), vec![master_way()], Some(READY)),
    );
    click(cx, "vault-export");
    type_into(cx, "vault-file", EXPORT_FILE);
    set(&page, cx, none());
    assert!(shown(cx, "vault-form-export") && shown(cx, "vault-export-nothing"));
    assert!(!shown(cx, "vault-export-yes") && !shown(cx, "vault-file"));
    assert!(!shown(cx, "vault-passphrase") && !shown(cx, "vault-proof-master"));
    assert!(shown(cx, "vault-cancel"));
    assert!(
        events
            .borrow()
            .iter()
            .all(|event| !matches!(event, VaultPageEvent::ExportRequested { .. })),
        "{:?}",
        events.borrow()
    );
}

/// The class of finding M9 of the third review: at a lock everything typed
/// and everything read of an export file goes at once, before the new state
/// of the vault arrives. On the old code the names out of the file stayed
/// in the page even after that state had come.
#[gpui::test]
fn a_lock_takes_what_was_typed_and_what_an_import_had_read_at_once(cx: &mut TestAppContext) {
    use mimir_ui::vault_content::HoldsVaultContent;
    let (page, cx, _events) = open(cx, open_with(vec![master_way()], Some(READY)));
    let read_a_file = |page: &Entity<VaultPage>, cx: &mut VisualTestContext| {
        click(cx, "vault-import");
        type_into(cx, "vault-file", EXPORT_FILE);
        type_into(cx, "vault-passphrase", PASSPHRASE);
        click(cx, "vault-import-read");
        let holds = ImportHolds {
            new: names(&["ssh/p-new/login"]),
            same: Vec::new(),
            conflicts: names(&["ssh/p-lab/login"]),
        };
        show_import(page, cx, holds);
        type_into(cx, "vault-passphrase", PASSPHRASE);
        assert!(page.read_with(cx, |page, cx| page.holds_vault_content(cx)));
    };
    let nothing = (Vec::<String>::new(), Vec::<String>::new());

    read_a_file(&page, cx);
    page.update(cx, |page, cx| page.vault_locked(cx));
    assert_eq!(typed_all(&page, cx), Typed::default());
    assert_eq!(page.read_with(cx, |page, _| page.import_names()), nothing);
    assert!(!page.read_with(cx, |page, cx| page.holds_vault_content(cx)));

    // The new state alone takes it as well: a lock whose event is late.
    set(&page, cx, locked_with(vec![master_way()], Some(READY)));
    set(&page, cx, open_with(vec![master_way()], Some(READY)));
    read_a_file(&page, cx);
    set(&page, cx, locked_with(vec![master_way()], Some(READY)));
    assert_eq!(page.read_with(cx, |page, _| page.import_names()), nothing);
    assert!(!page.read_with(cx, |page, cx| page.holds_vault_content(cx)));
}

/// Deleting the vault locks it first, and the window hears of every lock
/// and reads the state: the "locked" in between is not the answer to the
/// deletion, and the page still says at the end what was done.
#[gpui::test]
fn the_lock_before_a_deletion_is_not_taken_for_its_answer(cx: &mut TestAppContext) {
    use mimir_ui::vault_content::HoldsVaultContent;
    let (page, cx, events) = open(cx, open_with(vec![master_way()], Some(READY)));
    click(cx, "vault-delete-vault");
    type_into(cx, "vault-proof-master", MASTER);
    type_into(cx, "vault-delete-name-field", VAULT);
    click(cx, "vault-delete-vault-yes");
    assert_eq!(events.borrow().len(), 1, "{:?}", events.borrow());

    page.update(cx, |page, cx| page.vault_locked(cx));
    set(&page, cx, locked_with(vec![master_way()], Some(READY)));
    assert_eq!(done(&page, cx), None);
    set(&page, cx, not_set_up());
    assert_eq!(
        done(&page, cx),
        Some(mimir_ui::text("vault.done_deleted", "en"))
    );
}

#[gpui::test]
fn an_import_names_what_it_adds_by_profile_and_says_a_profile_that_is_not_here(
    cx: &mut TestAppContext,
) {
    let agent_vm = "c7ac9bd6e0f14a2b8d3e5f6a7b8c9d0e"; // gitleaks:allow (test dummy, not a key)
    let elsewhere = "0123456789abcdef0123456789abcdef"; // gitleaks:allow (test dummy, not a key)
    let view = VaultView {
        profiles: vec![
            KnownProfile {
                id: agent_vm.to_owned(),
                name: "Agent VM".to_owned(),
            },
            KnownProfile {
                id: "p-lab".to_owned(),
                name: "Lab".to_owned(),
            },
        ],
        ..open_with(vec![master_way()], Some(READY))
    };
    let (page, cx, _events) = open(cx, view);
    click(cx, "vault-import");
    type_into(cx, "vault-file", EXPORT_FILE);
    type_into(cx, "vault-passphrase", PASSPHRASE);
    click(cx, "vault-import-read");
    let new_here = format!("ssh/{agent_vm}/login");
    let new_elsewhere = format!("ssh/{elsewhere}/jump");
    show_import(
        &page,
        cx,
        ImportHolds {
            new: names(&[new_here.as_str(), new_elsewhere.as_str()]),
            same: Vec::new(),
            conflicts: names(&["ssh/p-lab/login"]),
        },
    );
    assert!(shown(cx, "vault-import-new"));

    // Added ones are named as other values are: profile and secret. A
    // profile this machine does not have is said in words, with the start
    // of its id.
    let (added, conflicts) = page.read_with(cx, |page, _| page.import_names());
    assert_eq!(
        added,
        [
            "Agent VM \u{b7} Login".to_owned(),
            "a profile not on this machine (id 01234567\u{2026}) \u{b7} Jump host".to_owned(),
        ]
    );
    assert_eq!(conflicts, ["Lab \u{b7} Login".to_owned()]);
    for label in added.iter().chain(&conflicts) {
        assert!(!label.contains("ssh/"), "{label}");
    }
    for locale in ["en", "de"] {
        let words = mimir_ui::text("vault.import_profile_elsewhere", locale);
        assert!(words.contains("%{id}"), "{locale}: {words}");
    }
}

#[test]
fn replacing_on_import_says_that_the_value_here_is_gone_for_good() {
    assert_eq!(
        mimir_ui::text("vault.import_replaced", "en"),
        "Is replaced with the one in the file. The value here is then gone for good."
    );
    assert!(mimir_ui::text("vault.import_replaced", "de").contains("endgültig weg"));
    // What stays is said apart from it.
    assert!(!mimir_ui::text("vault.import_kept", "en").contains("gone"));
}

#[gpui::test]
fn a_way_is_offered_for_removal_only_where_enough_ways_in_would_be_left(cx: &mut TestAppContext) {
    // The rule of the core: a master password, or at least two other ways,
    // must stay.
    let third = || key_way("w-key-third", "Third key");
    let (page, cx, _events) = open(cx, VaultView::default());
    let cases: Vec<(&str, Vec<VaultWay>, Vec<bool>)> = vec![
        ("the master password alone", vec![master_way()], vec![false]),
        (
            "a master password and a key",
            vec![master_way(), desk_key()],
            vec![false, true],
        ),
        (
            "two keys",
            vec![desk_key(), spare_key()],
            vec![false, false],
        ),
        (
            "a master password and two keys",
            vec![master_way(), desk_key(), spare_key()],
            vec![true, true, true],
        ),
        (
            "three keys",
            vec![desk_key(), spare_key(), third()],
            vec![true, true, true],
        ),
    ];
    for (name, ways, removable) in cases {
        set(&page, cx, VaultView::default());
        set(&page, cx, open_with(ways, Some(READY)));
        for (index, expected) in removable.iter().enumerate() {
            let action = format!("vault-way-remove-{index}");
            assert_eq!(shown(cx, &action), *expected, "{name}: {action}");
        }
    }

    // The ways change while a way is about to be removed, so that it may
    // not go any more: the form goes with its action.
    set(&page, cx, VaultView::default());
    set(
        &page,
        cx,
        open_with(vec![master_way(), desk_key(), spare_key()], Some(READY)),
    );
    click(cx, "vault-way-remove-0");
    assert!(shown(cx, "vault-form-remove"));
    set(
        &page,
        cx,
        open_with(vec![master_way(), desk_key()], Some(READY)),
    );
    assert!(!shown(cx, "vault-form-remove"));
    assert!(!shown(cx, "vault-way-remove-0") && shown(cx, "vault-way-remove-1"));
}

// Deleting the vault loses Mimir's SSH keys too (docs/SPEC.md, "Tresor
// löschen"): the question counts and names them and the profiles that log
// in with them.

#[test]
fn the_loss_of_a_vault_counts_its_keys_and_handles_besides_the_secrets_of_profiles() {
    let keys = kept_keys();
    // No secret of a profile, but keys: the vault does not keep "nothing".
    let only_keys = loses_text(0, &keys);
    assert_eq!(
        only_keys,
        "Deleting the vault loses what it keeps: 1 SSH key in the vault, the handle of 1 SSH \
         key on a hardware key, the seals, the sealed record of the agents, and every way into \
         it. None of it comes back."
    );
    let all = loses_text(
        2,
        &[
            keys[0].clone(),
            keys[0].clone(),
            keys[1].clone(),
            keys[1].clone(),
        ],
    );
    for part in [
        "2 passwords and passphrases of profiles",
        "2 SSH keys in the vault",
        "the handles of 2 SSH keys on hardware keys",
    ] {
        assert!(all.contains(part), "{part}: {all}");
    }
    // The same words in German, part by part.
    for (key, german) in [
        (
            "vault.loses_secrets_one",
            "1 Passwort oder Passphrase eines Profils",
        ),
        ("vault.loses_vault_keys_one", "1 SSH-Schlüssel im Tresor"),
        (
            "vault.loses_handles_one",
            "das Handle von 1 SSH-Schlüssel auf einem Hardware-Schlüssel",
        ),
    ] {
        assert_eq!(mimir_ui::text(key, "de"), german);
    }
    assert!(mimir_ui::text("vault.delete_loses", "de").contains("Nichts davon kommt zurück"));
    assert!(mimir_ui::text("vault.delete_keys_users", "de").contains("können es danach nicht mehr"));

    // Who can no longer log in, by name; and without a key nothing is said.
    assert_eq!(
        vault_page::keys_lost_text(&[], &["Build box".to_owned()]),
        None
    );
    let users = vault_page::keys_lost_text(&keys, &["Build box".to_owned(), "Pi".to_owned()])
        .expect("said");
    assert!(
        users.contains(
            "These profiles log in with one of these keys and cannot any more \
                        afterwards: Build box, Pi."
        ),
        "{users}"
    );
    assert!(users.contains("cannot make the same keys again"), "{users}");
    let nobody = vault_page::keys_lost_text(&keys, &[]).expect("said");
    assert!(
        nobody.contains("A profile that logs in with one of these keys"),
        "{nobody}"
    );
}

#[gpui::test]
fn the_question_before_deleting_the_vault_names_its_keys_and_who_logs_in_with_them(
    cx: &mut TestAppContext,
) {
    let view = VaultView {
        ssh_keys: kept_keys(),
        key_users: vec!["Build box".to_owned()],
        ..open_with(vec![master_way()], None)
    };
    let (page, cx, events) = open(cx, view);
    click(cx, "vault-delete-vault");
    assert!(shown(cx, "vault-form-delete"));
    // Each key by name and kind, and the sentence about the profiles,
    // inside the page and below what the vault loses.
    let loses = bounds(cx, "vault-delete-loses");
    for selector in [
        "vault-delete-key-0",
        "vault-delete-key-1",
        "vault-delete-keys-lost",
    ] {
        let drawn = bounds(cx, selector);
        assert!(inside(drawn, bounds(cx, "vault-main")), "{selector}");
        assert!(drawn.top() >= loses.bottom() - px(0.5), "{selector}");
    }
    let view = view_of(&page, cx);
    assert_eq!(view.key_users, ["Build box"]);
    // Still hard to do: nothing is asked of the core before the proof and
    // the name, and Enter in the fields deletes nothing.
    type_into(cx, "vault-proof-master", MASTER);
    type_into(cx, "vault-delete-name-field", VAULT);
    cx.simulate_keystrokes("enter");
    assert!(
        !events
            .borrow()
            .iter()
            .any(|event| matches!(event, VaultPageEvent::DeleteVaultRequested { .. })),
        "Enter deletes nothing"
    );
    // A vault without keys says nothing about keys.
    click(cx, "vault-delete-vault-no");
    set(&page, cx, open_with(vec![master_way()], None));
    click(cx, "vault-delete-vault");
    assert!(shown(cx, "vault-delete-loses"));
    assert!(!shown(cx, "vault-delete-key-0") && !shown(cx, "vault-delete-keys-lost"));
}

// Locks itself (`docs/SPEC.md`, "Selbstsperre des Tresors").

use mimir_proto::{VaultAutoLock, VaultLocking, VaultMemory};
use mimir_ui::vault_page::{auto_lock_text, wait_words};

/// Mimir's memory protected as a whole, as in a run whose protection held.
const PROTECTED: VaultMemory = VaultMemory {
    not_dumpable: true,
    no_core_file: true,
    open_anyway: false,
    shut_by_start: false,
    swap: mimir_proto::VaultSwap::None,
    key_memory: mimir_proto::VaultKeyMemory::Locked,
};

/// How the vault locks itself as the core says it: this choice, this time
/// left, no wrong master password, a suspend noticed and a screen lock not
/// (logind tried and not reached), and the memory protected.
fn locking(auto_lock: VaultAutoLock, locks_in_seconds: Option<u64>) -> VaultLocking {
    VaultLocking {
        auto_lock,
        locks_in_seconds,
        failed_attempts: 0,
        password_wait_seconds: 0,
        password_closed: false,
        suspend_watched: true,
        screen_lock_watched: false,
        screen_saver_watched: false,
        screen_lock_heard: false,
        held_instead: None,
        screen_lock_not_asked: false,
        memory: PROTECTED,
    }
}

/// Does what the owner does when the core said how the vault locks itself.
fn tell_locking(page: &Entity<VaultPage>, cx: &mut VisualTestContext, locking: VaultLocking) {
    page.update(cx, |page, cx| page.set_locking(locking, cx));
}

/// A text of the page with a wait in the place of `%{wait}`.
fn with_wait(key: &str, wait: &str) -> String {
    mimir_ui::text(key, "en").replace("%{wait}", wait)
}

#[test]
fn the_waits_and_the_choices_of_the_lock_are_said_in_both_languages() {
    assert_eq!(wait_words(4), "4 s");
    assert_eq!(wait_words(119), "119 s");
    // From two minutes on in whole minutes, never less than is left.
    assert_eq!(wait_words(120), "2 min");
    assert_eq!(wait_words(121), "3 min");
    assert_eq!(wait_words(3600), "60 min");
    assert_eq!(
        auto_lock_text(VaultAutoLock::After30Minutes),
        "After 30 minutes"
    );
    assert_eq!(
        auto_lock_text(VaultAutoLock::OnlyScreenLockAndSuspend),
        "Only on screen lock and suspend"
    );
    assert_eq!(
        mimir_ui::text("vault.auto_lock_title", "de"),
        "Selbstsperre"
    );
    // It is said plainly whether a screen lock is noticed, and why not
    // where it is not.
    assert!(mimir_ui::text("vault.auto_lock_screen_noticed", "en")
        .contains("notices a screen lock and a suspend through logind"));
    assert!(mimir_ui::text("vault.auto_lock_screen_not_noticed", "en")
        .contains("does not notice a screen lock: logind cannot be reached"));
    for key in [
        "vault.auto_lock_about",
        "vault.auto_lock_5",
        "vault.auto_lock_screen",
        "vault.auto_lock_screen_noticed",
        "vault.auto_lock_screen_not_noticed",
        "vault.auto_lock_nothing_noticed",
        "vault.auto_lock_held_not_sealed",
        "vault.auto_lock_held_no_screen_lock",
        "vault.auto_lock_held_no_lock_yet",
        "vault.auto_lock_saver_too",
        "vault.auto_lock_saver_alone",
        "vault.auto_lock_suspend_by_clocks",
        "vault.auto_lock_suspend_not_noticed",
        "vault.auto_lock_lock_heard",
        "vault.auto_lock_lock_not_heard",
        "vault.locks_in",
        "vault.locks_never_by_time",
        "vault.master_failed",
        "vault.master_wait",
        "vault.master_closed",
        "vault.master_wait_key",
        "vault.try_later",
        "vault.try_later_soon",
    ] {
        let english = mimir_ui::text(key, "en");
        let german = mimir_ui::text(key, "de");
        assert!(german != key && !german.is_empty(), "{key} is missing");
        assert_ne!(german, english, "{key}");
    }
}

#[gpui::test]
fn the_page_says_what_this_run_notices_as_the_core_says_it(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, open_with(vec![master_way()], Some(READY)));
    assert_eq!(page.read_with(cx, |page, _| page.noticed_says()), None);
    // Suspend, logind, screen saver, a lock heard; and what is said. That
    // Mimir listens and that it heard a lock are two sentences: fails if the
    // first is taken for the second, or a source is named that is not there.
    let (yet, heard) = ("lock_not_heard", "lock_heard");
    let cases: [([bool; 4], &[&str]); 7] = [
        ([true, true, false, false], &["screen_noticed", yet]),
        ([true, true, false, true], &["screen_noticed", heard]),
        (
            [true, true, true, false],
            &["screen_noticed", "saver_too", yet],
        ),
        // logind is not there, the screen saver is; the clocks tell a
        // suspend, or nothing does.
        (
            [true, false, true, true],
            &["saver_alone", "suspend_by_clocks", heard],
        ),
        (
            [false, false, true, false],
            &["saver_alone", "suspend_not_noticed", yet],
        ),
        // Neither is there.
        ([true, false, false, false], &["screen_not_noticed"]),
        ([false, false, false, false], &["nothing_noticed"]),
    ];
    for (now, keys) in cases {
        let [suspend_watched, screen_lock_watched, screen_saver_watched, screen_lock_heard] = now;
        tell_locking(
            &page,
            cx,
            VaultLocking {
                suspend_watched,
                screen_lock_watched,
                screen_saver_watched,
                screen_lock_heard,
                ..locking(VaultAutoLock::After30Minutes, Some(60))
            },
        );
        let sentences: Vec<String> = keys
            .iter()
            .map(|key| mimir_ui::text(&format!("vault.auto_lock_{key}"), "en"))
            .collect();
        assert_eq!(
            page.read_with(cx, |page, _| page.noticed_says()),
            Some(sentences.join(" ")),
            "{keys:?}"
        );
        assert!(shown(cx, "vault-auto-lock-noticed"), "{keys:?}");
    }
}

/// Where a source stands and no lock was heard yet, the line says how to try
/// the locker; where none stands there is nothing to try. Fails if
/// `held_instead_says` does not tell the two apart.
#[gpui::test]
fn the_page_says_that_the_choice_holds_once_a_lock_was_heard(cx: &mut TestAppContext) {
    use mimir_proto::{VaultAutoLockHeld, VaultAutoLockWhy};
    let (page, cx, _events) = open(cx, open_with(vec![master_way()], Some(READY)));
    let thirty = auto_lock_text(VaultAutoLock::After30Minutes);
    for (logind, saver, key) in [
        (true, false, "vault.auto_lock_held_no_lock_yet"),
        (false, true, "vault.auto_lock_held_no_lock_yet"),
        (false, false, "vault.auto_lock_held_no_screen_lock"),
    ] {
        tell_locking(
            &page,
            cx,
            VaultLocking {
                screen_lock_watched: logind,
                screen_saver_watched: saver,
                held_instead: Some(VaultAutoLockHeld {
                    auto_lock: VaultAutoLock::After30Minutes,
                    why: VaultAutoLockWhy::ScreenLockNotHeard,
                }),
                ..locking(VaultAutoLock::OnlyScreenLockAndSuspend, Some(60))
            },
        );
        assert_eq!(
            page.read_with(cx, |page, _| page.held_instead_says()),
            Some(mimir_ui::text(key, "en").replace("%{held}", &thirty)),
            "{logind} {saver}"
        );
    }
}

/// Finding M7 of the third review: where the chosen time without use does
/// not hold (no seal, or never by time without a screen lock heard), the
/// page says what holds and why; a choice without its seal can be chosen
/// again to make it the user's word. Before, the page showed the choice
/// as if it held, and offered no way to seal it.
#[gpui::test]
fn the_page_says_what_holds_instead_of_the_choice_and_why(cx: &mut TestAppContext) {
    use mimir_proto::{VaultAutoLockHeld, VaultAutoLockWhy};
    let (page, cx, events) = open(cx, open_with(vec![master_way()], Some(READY)));
    tell_locking(&page, cx, locking(VaultAutoLock::After30Minutes, Some(60)));
    assert_eq!(page.read_with(cx, |page, _| page.held_instead_says()), None);
    assert!(!shown(cx, "vault-auto-lock-held"));

    let instead = |why| VaultLocking {
        held_instead: Some(VaultAutoLockHeld {
            auto_lock: VaultAutoLock::After30Minutes,
            why,
        }),
        ..locking(VaultAutoLock::OnlyScreenLockAndSuspend, Some(60))
    };
    tell_locking(&page, cx, instead(VaultAutoLockWhy::NotSealed));
    let thirty = auto_lock_text(VaultAutoLock::After30Minutes);
    assert_eq!(
        page.read_with(cx, |page, _| page.held_instead_says()),
        Some(mimir_ui::text("vault.auto_lock_held_not_sealed", "en").replace("%{held}", &thirty))
    );
    assert!(shown(cx, "vault-auto-lock-held"));
    assert_in_order(
        cx,
        &[
            "vault-locks-in",
            "vault-auto-lock-held",
            "vault-auto-lock-choices",
        ],
    );
    // The choice without its seal is asked for again: that seals it.
    click(cx, "vault-auto-lock-only_screen_lock_and_suspend");
    assert_eq!(
        *events.borrow(),
        vec![VaultPageEvent::AutoLockChosen(
            VaultAutoLock::OnlyScreenLockAndSuspend
        )]
    );

    tell_locking(&page, cx, instead(VaultAutoLockWhy::ScreenLockNotHeard));
    assert_eq!(
        page.read_with(cx, |page, _| page.held_instead_says()),
        Some(
            mimir_ui::text("vault.auto_lock_held_no_screen_lock", "en").replace("%{held}", &thirty)
        )
    );
    // Sealed, it stands: not asked for again.
    click(cx, "vault-auto-lock-only_screen_lock_and_suspend");
    assert_eq!(events.borrow().len(), 1);
}

/// Finding N9 of the fourth review: a shorter entry without its seal, or
/// a sealed choice whose entry is gone or changed, holds instead of the
/// choice; the page says which and why, and the choice is asked for again
/// when it is chosen once more (that makes it the only entry, sealed).
/// Before, the page had no words for either, and a choice that "stood"
/// was not sent again.
#[gpui::test]
fn the_page_says_when_another_entry_or_a_changed_seal_holds_and_asks_again(
    cx: &mut TestAppContext,
) {
    use mimir_proto::{VaultAutoLockHeld, VaultAutoLockWhy};
    let (page, cx, events) = open(cx, open_with(vec![master_way()], Some(READY)));
    let five = auto_lock_text(VaultAutoLock::After5Minutes);
    for (why, key) in [
        (
            VaultAutoLockWhy::ShorterNotSealed,
            "vault.auto_lock_held_shorter_not_sealed",
        ),
        (
            VaultAutoLockWhy::SealedChoiceChanged,
            "vault.auto_lock_held_sealed_choice_changed",
        ),
    ] {
        events.borrow_mut().clear();
        tell_locking(
            &page,
            cx,
            VaultLocking {
                held_instead: Some(VaultAutoLockHeld {
                    auto_lock: VaultAutoLock::After5Minutes,
                    why,
                }),
                ..locking(VaultAutoLock::After60Minutes, Some(60))
            },
        );
        assert_eq!(
            page.read_with(cx, |page, _| page.held_instead_says()),
            Some(mimir_ui::text(key, "en").replace("%{held}", &five))
        );
        assert!(shown(cx, "vault-auto-lock-held"));
        click(cx, "vault-auto-lock-after_60_minutes");
        assert_eq!(
            *events.borrow(),
            vec![VaultPageEvent::AutoLockChosen(
                VaultAutoLock::After60Minutes
            )],
            "{why:?}"
        );
    }
}

/// A run a test drives does not listen to logind at all, and the core says
/// so: the page says that, not "logind cannot be reached", which would
/// send whoever reads it looking for a fault that is none.
#[gpui::test]
fn a_run_that_does_not_listen_to_logind_says_why_and_not_that_logind_is_unreachable(
    cx: &mut TestAppContext,
) {
    let (page, cx, _events) = open(cx, open_with(vec![master_way()], Some(READY)));
    for (suspend_watched, key) in [
        (true, "vault.auto_lock_screen_not_asked"),
        (false, "vault.auto_lock_nothing_not_asked"),
    ] {
        tell_locking(
            &page,
            cx,
            VaultLocking {
                suspend_watched,
                screen_lock_not_asked: true,
                ..locking(VaultAutoLock::After30Minutes, Some(60))
            },
        );
        let said = page.read_with(cx, |page, _| page.noticed_says());
        assert_eq!(said, Some(mimir_ui::text(key, "en")), "{key}");
        assert!(shown(cx, "vault-auto-lock-noticed"), "{key}");
        for (locale, test, unreachable) in [
            ("en", "a test drives it", "cannot be reached"),
            ("de", "Ein Test steuert es", "nicht zu erreichen"),
        ] {
            let text = mimir_ui::text(key, locale);
            assert!(
                text.to_lowercase().contains(&test.to_lowercase()),
                "{locale}: {text}"
            );
            assert!(!text.contains(unreachable), "{locale}: {text}");
        }
    }
}

#[gpui::test]
fn nothing_of_the_lock_is_shown_before_the_owner_says_how_it_stands(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, open_with(vec![master_way()], Some(READY)));
    assert!(!shown(cx, "vault-auto-lock-section"));
    assert_eq!(page.read_with(cx, |page, _| page.locks_in_says()), None);
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
}

#[gpui::test]
fn the_time_without_use_is_chosen_on_the_page_and_marked_once_it_is_kept(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, open_with(vec![master_way()], Some(READY)));
    tell_locking(
        &page,
        cx,
        locking(VaultAutoLock::After30Minutes, Some(29 * 60 + 5)),
    );

    assert!(shown(cx, "vault-auto-lock-section"));
    for choice in VaultAutoLock::ALL {
        assert!(
            shown(cx, &format!("vault-auto-lock-{}", choice.word())),
            "{choice:?}"
        );
    }
    // The time left, rounded up, and what is not noticed, said plainly.
    assert_eq!(
        page.read_with(cx, |page, _| page.locks_in_says()),
        Some(with_wait("vault.locks_in", "30 min"))
    );
    assert!(shown(cx, "vault-locks-in"));
    assert!(shown(cx, "vault-auto-lock-noticed"));
    // Under the kept secrets, before export and import.
    assert_in_order(
        cx,
        &[
            "vault-auto-lock-section",
            "vault-locks-in",
            "vault-auto-lock-choices",
            "vault-auto-lock-noticed",
            "vault-transfer-section",
        ],
    );

    // A choice goes to the owner; the mark stays where it is until the
    // owner says the choice is kept.
    click(cx, "vault-auto-lock-after_5_minutes");
    assert_eq!(
        *events.borrow(),
        vec![VaultPageEvent::AutoLockChosen(VaultAutoLock::After5Minutes)]
    );
    assert_eq!(
        page.read_with(cx, |page, _| page.locking().map(|kept| kept.auto_lock)),
        Some(VaultAutoLock::After30Minutes)
    );
    // The choice that stands is not asked for again.
    click(cx, "vault-auto-lock-after_30_minutes");
    assert_eq!(events.borrow().len(), 1);

    // Only on screen lock and suspend: never by time, and the page says so.
    tell_locking(
        &page,
        cx,
        locking(VaultAutoLock::OnlyScreenLockAndSuspend, None),
    );
    assert_eq!(
        page.read_with(cx, |page, _| page.locks_in_says()),
        Some(mimir_ui::text("vault.locks_never_by_time", "en"))
    );
    // A locked vault has no time left, and the choice is there all the same.
    set(&page, cx, locked_with(vec![master_way()], Some(READY)));
    assert_eq!(page.read_with(cx, |page, _| page.locks_in_says()), None);
    assert!(shown(cx, "vault-auto-lock-section"));
    assert!(!shown(cx, "vault-locks-in"));
}

#[gpui::test]
fn after_wrong_master_passwords_the_page_says_how_long_and_that_a_key_still_opens(
    cx: &mut TestAppContext,
) {
    let (page, cx, _events) = open(cx, locked_with(vec![master_way(), desk_key()], Some(READY)));
    let mut wrong = locking(VaultAutoLock::After30Minutes, None);
    wrong.failed_attempts = 7;
    wrong.password_wait_seconds = 4;
    tell_locking(&page, cx, wrong);

    let says = page
        .read_with(cx, |page, _| page.master_wait_says())
        .expect("the page says how long");
    assert!(says.contains(&counted("vault.master_failed", 7)), "{says}");
    assert!(
        says.contains(&with_wait("vault.master_wait", "4 s")),
        "{says}"
    );
    assert!(
        says.contains(&mimir_ui::text("vault.master_wait_key", "en")),
        "{says}"
    );
    assert!(shown(cx, "vault-master-wait"));
    assert!(above(
        bounds(cx, "vault-master"),
        bounds(cx, "vault-master-wait")
    ));

    // At the limit: closed for an hour, never for good.
    wrong.failed_attempts = 20;
    wrong.password_wait_seconds = 3600;
    wrong.password_closed = true;
    tell_locking(&page, cx, wrong);
    let says = page
        .read_with(cx, |page, _| page.master_wait_says())
        .unwrap();
    assert!(
        says.contains(&with_wait("vault.master_closed", "60 min")),
        "{says}"
    );

    // Where no key can open now there is no word about one: this run cannot
    // talk to them, or sends none a PIN, or the only one is at its reserve.
    // Fails if the page looks only at whether a key is a way in.
    let key_opens = mimir_ui::text("vault.master_wait_key", "en");
    let sends = |sends| KeyStatus::Ready { tries: 3, sends };
    for (ways, key, said) in [
        (vec![desk_key()], None, false),
        (vec![desk_key()], Some(KeyStatus::Unavailable), false),
        (vec![desk_key()], Some(sends(KeySends::NotThisRun)), false),
        (vec![desk_key()], Some(sends(KeySends::NotReserve)), false),
        (
            vec![desk_key(), spare_key()],
            Some(sends(KeySends::NotReserve)),
            true,
        ),
        // Not plugged in yet: it still opens once it is.
        (vec![desk_key()], Some(KeyStatus::NoKey), true),
    ] {
        let ways = [vec![master_way()], ways].concat();
        set(&page, cx, locked_with(ways, key));
        let says = page
            .read_with(cx, |page, _| page.master_wait_says())
            .unwrap();
        assert_eq!(says.contains(&key_opens), said, "{key:?}: {says}");
    }

    // Without a hardware key there is no word about one.
    set(&page, cx, locked_with(vec![master_way()], Some(READY)));
    let says = page
        .read_with(cx, |page, _| page.master_wait_says())
        .unwrap();
    assert!(!says.contains(&mimir_ui::text("vault.master_wait_key", "en")));

    // The right one sets it back: nothing more is said.
    tell_locking(&page, cx, locking(VaultAutoLock::After30Minutes, None));
    assert_eq!(page.read_with(cx, |page, _| page.master_wait_says()), None);
    assert!(!shown(cx, "vault-master-wait"));
}

#[gpui::test]
fn a_master_password_that_was_not_tried_is_said_in_plain_words(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, locked_with(vec![master_way(), desk_key()], Some(READY)));
    type_into(cx, "vault-master", MASTER);
    click(cx, "vault-unlock");
    let refusals = match events.borrow().as_slice() {
        [event @ VaultPageEvent::UnlockRequested(_)] => event.refusals(),
        other => panic!("{other:?}"),
    };
    let refusal = refusals.of(ErrorCode::TryLater);
    assert_eq!(refusal, VaultRefusal::TryLater);
    refuse(&page, cx, refusal);

    // Not "that did not work": what happened, and that a key still opens.
    let key = mimir_ui::text("vault.master_wait_key", "en");
    assert_eq!(
        problem(&page, cx),
        Some(format!(
            "{} {key}",
            mimir_ui::text("vault.try_later_soon", "en")
        ))
    );
    assert_ne!(
        problem(&page, cx),
        Some(mimir_ui::text("vault.failed", "en"))
    );
    assert!(above(
        bounds(cx, "vault-master"),
        bounds(cx, "vault-problem")
    ));
    // Once the owner says how long, the page says it.
    let mut wrong = locking(VaultAutoLock::After30Minutes, None);
    wrong.failed_attempts = 6;
    wrong.password_wait_seconds = 8;
    tell_locking(&page, cx, wrong);
    assert_eq!(
        problem(&page, cx),
        Some(format!("{} {key}", with_wait("vault.try_later", "8 s")))
    );
    // Said once: not again under the field beside the refusal.
    assert!(!shown(cx, "vault-master-wait"));
}

#[gpui::test]
fn a_directory_of_the_vault_mimir_does_not_use_is_said_as_such(cx: &mut TestAppContext) {
    // Finding L7 of the second review: a vault directory that is a link,
    // and a file system without hard links, were "that did not work".
    let (page, cx, events) = open(cx, locked_with(vec![master_way(), desk_key()], Some(READY)));
    type_into(cx, "vault-master", MASTER);
    click(cx, "vault-unlock");
    let refusals = match events.borrow().as_slice() {
        [event @ VaultPageEvent::UnlockRequested(_)] => event.refusals(),
        other => panic!("{other:?}"),
    };
    for (code, refusal, key) in [
        (
            ErrorCode::VaultPlaceRefused,
            VaultRefusal::PlaceRefused,
            "vault.place_refused",
        ),
        (
            ErrorCode::NoHardLinks,
            VaultRefusal::NoHardLinks,
            "vault.no_hard_links",
        ),
    ] {
        assert_eq!(refusals.of(code), refusal);
        refuse(&page, cx, refusal);
        assert_eq!(problem(&page, cx), Some(mimir_ui::text(key, "en")));
        assert!(shown(cx, "vault-problem"));
        for locale in ["en", "de"] {
            assert_ne!(
                mimir_ui::text(key, locale),
                mimir_ui::text("vault.failed", locale)
            );
        }
    }
}

#[gpui::test]
fn a_new_master_password_says_that_old_copies_still_open(cx: &mut TestAppContext) {
    // Finding M5 of the second review: the page said an old copy of the
    // vault then opens nothing that it keeps now. It does, with the old way
    // in, for what it held then.
    let (_page, cx, _events) = open(cx, locked_with(vec![master_way(), desk_key()], Some(READY)));
    assert!(!shown(cx, "vault-old-copies"));
    click(cx, "vault-change-password");
    assert!(shown(cx, "vault-form-change") && shown(cx, "vault-old-copies"));
    for locale in ["en", "de"] {
        let explained = mimir_ui::text("vault.new_key_explained", locale);
        let old_copies = mimir_ui::text("vault.old_copies", locale);
        assert!(!explained.contains("nothing") && !explained.contains("nichts"));
        assert!(
            old_copies.contains("passwords") || old_copies.contains("Passwörter"),
            "{locale}: {old_copies}"
        );
    }
}

/// Finding V-M3 of the audit of the vault (25 December 2026): the form
/// that makes a new key of the vault says what that renews by itself (the
/// key of the record) and what it cannot, and names Mimir's SSH keys in the
/// vault, which go on logging in for whoever read their seeds before.
///
/// Fails if `old_copies_block` stops at the sentence about old copies, or
/// if `VaultPage::old_ssh_keys_says` names a key whose secret part is not
/// in the vault (the one on a hardware key) or none at all.
#[gpui::test]
fn a_new_key_of_the_vault_names_what_it_renews_and_the_ssh_keys_it_cannot(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, locked_with(vec![master_way(), desk_key()], Some(READY)));
    click(cx, "vault-change-password");
    assert!(shown(cx, "vault-form-change"));
    assert!(shown(cx, "vault-new-key-renews"));
    // No SSH key in the vault: none is named.
    assert_eq!(page.read_with(cx, |page, _| page.old_ssh_keys_says()), None);
    assert!(!shown(cx, "vault-new-key-ssh-keys"));

    page.update(cx, |page, cx| page.set_ssh_keys(kept_keys(), cx));
    let says = page
        .read_with(cx, |page, _| page.old_ssh_keys_says())
        .expect("the key in the vault is named");
    assert!(says.contains("Laptop"), "{says}");
    assert!(!says.contains("Stick"), "a key on a hardware key: {says}");
    assert!(shown(cx, "vault-new-key-ssh-keys"));
    for locale in ["en", "de"] {
        let renews = mimir_ui::text("vault.new_key_renews", locale);
        assert!(
            renews.contains("record") || renews.contains("Aufzeichnung"),
            "{locale}: {renews}"
        );
        let keys = mimir_ui::text("vault.new_key_ssh_keys", locale);
        assert!(keys.contains("authorized_keys"), "{locale}: {keys}");
        assert!(keys.contains("%{names}"), "{locale}: {keys}");
    }
}

// Mimir's memory not protected (`docs/SPEC.md`, "Tresor ohne Schutz des
// Speichers").

/// What the core says where the protection of the memory did not hold:
/// the program is dumpable; the user has not chosen anything yet.
const DUMPABLE: VaultMemory = VaultMemory {
    not_dumpable: false,
    no_core_file: true,
    open_anyway: false,
    shut_by_start: false,
    swap: mimir_proto::VaultSwap::None,
    key_memory: mimir_proto::VaultKeyMemory::Locked,
};

/// How the vault locks itself, with Mimir's memory as `memory` says.
fn with_memory(memory: VaultMemory) -> VaultLocking {
    VaultLocking {
        memory,
        ..locking(VaultAutoLock::After30Minutes, None)
    }
}

/// Finding NT-M5 of the review of 25 December 2026: a run whose vault the
/// start shut (LD_PRELOAD and the like) still showed the field for the
/// master password, and the user was led to type it into exactly the run
/// that should never see it. The page shows the reason instead, with no
/// field, no key that opens and no "open anyway", narrow and wide.
///
/// Fails without `shut_by_start` in `memory_unprotected`, `memory_says`
/// and `memory_blocks` of `src/vault_page.rs`, or without
/// `VaultMemory::may_open` asking it (`mimir-proto`).
#[gpui::test]
fn a_vault_shut_by_the_start_shows_the_reason_and_asks_for_no_secret(cx: &mut TestAppContext) {
    let ways = vec![master_way(), desk_key()];
    let known = Some(VaultMemory::SHUT_BY_START);
    let (page, cx, events) = open_knowing(cx, locked_with(ways, Some(READY)), known);
    // Finding M6 of the review of 25 December 2026: this asked for the field
    // here, "before the owner said anything", and so held the defect fast.
    // The start is known when the page is made.
    assert!(!shown(cx, "vault-master"), "from the first frame on");
    assert!(shown(cx, "vault-memory"), "and the reason is there");
    // Nothing the owner says later lifts it.
    tell_locking(&page, cx, with_memory(PROTECTED));
    assert!(!shown(cx, "vault-master"));
    let shut = VaultMemory {
        shut_by_start: true,
        ..PROTECTED
    };
    assert!(!shut.may_open() && shut.is_protected());
    tell_locking(&page, cx, with_memory(shut));
    assert!(page.read_with(cx, |page, _| page.memory_shut()));
    for width in [NARROW, WIDE] {
        cx.simulate_resize(size(px(width), px(TALL)));
        assert!(!shown(cx, "vault-master"), "at {width}");
        assert!(!shown(cx, "vault-unlock"), "at {width}");
        assert!(!shown(cx, "vault-way-open-1"), "no key opens at {width}");
        assert!(!shown(cx, "vault-change-password"), "at {width}");
        assert!(
            !shown(cx, "vault-open-anyway"),
            "nothing to choose at {width}"
        );
        assert!(shown(cx, "vault-memory"), "the reason at {width}");
    }
    let says = page.read_with(cx, |page, _| page.memory_says());
    assert_eq!(
        says,
        [
            mimir_ui::text("vault.start_shut", "en"),
            mimir_ui::text("vault.start_shut_nothing_typed", "en"),
            mimir_ui::text("vault.start_shut_what_to_do", "en"),
        ]
    );
    for locale in ["de", "en"] {
        let reason = mimir_ui::text("vault.start_shut", locale);
        for variable in ["LD_PRELOAD", "LD_AUDIT", "LD_LIBRARY_PATH"] {
            assert!(reason.contains(variable), "{locale}: {variable}");
        }
    }
    // Nothing was asked of the owner.
    assert!(!events.borrow().iter().any(|event| matches!(
        event,
        VaultPageEvent::UnlockRequested(_) | VaultPageEvent::OpenUnprotectedRequested
    )));
    // The same with a memory that is not protected either: the choice
    // "open anyway" is not offered, since it would lift nothing.
    tell_locking(
        &page,
        cx,
        with_memory(VaultMemory {
            shut_by_start: true,
            ..DUMPABLE
        }),
    );
    assert!(!shown(cx, "vault-open-anyway"));
    assert!(!shown(cx, "vault-master"));
}

/// Finding M6 of the review of 25 December 2026: until somebody has said
/// whether the vault may be opened in this run, the page has no field for a
/// secret and no key that opens, and says that it is asking. Then the field is
/// there.
///
/// Fails if `memory_shut` takes "not known" for "may be opened".
#[gpui::test]
fn no_secret_is_asked_for_before_it_is_known_that_the_vault_may_open(cx: &mut TestAppContext) {
    for view in [
        locked_with(vec![master_way(), desk_key()], Some(READY)),
        not_set_up(),
    ] {
        let (page, cx, _events) = open_knowing(cx, view, None);
        for field in ["vault-master", "vault-unlock", "vault-way-open-1"] {
            assert!(!shown(cx, field), "{field}");
        }
        assert!(shown(cx, "vault-memory-asking"));
        assert!(!shown(cx, "vault-open-anyway"), "nothing to choose yet");
        tell_locking(&page, cx, with_memory(PROTECTED));
        assert!(shown(cx, "vault-master"));
        assert!(!shown(cx, "vault-memory-asking"));
    }
}

/// Finding V-M1 of the audit of the vault (25 December 2026): Mimir does
/// not lock its memory, so the page says where swap can carry the key of an
/// open vault to a disk, and what to do about it. It shuts nothing: the
/// vault opens as always. Nothing is said where there is no swap or all of
/// it is kept.
///
/// Fails if `VaultPage::swap_says` says nothing for `OnDisk` or `Unknown`,
/// or if `swap_blocks` is not part of the page of a locked vault.
#[gpui::test]
fn swap_in_clear_is_said_on_the_page_and_shuts_nothing(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, locked_with(vec![master_way()], Some(READY)));
    let with_swap = |swap| with_memory(VaultMemory { swap, ..PROTECTED });
    for kept in [mimir_proto::VaultSwap::None, mimir_proto::VaultSwap::Kept] {
        tell_locking(&page, cx, with_swap(kept));
        assert_eq!(page.read_with(cx, |page, _| page.swap_says()), None);
        assert!(!shown(cx, "vault-swap"), "{kept:?}");
    }
    for (swap, key) in [
        (mimir_proto::VaultSwap::OnDisk, "vault.swap_on_disk"),
        (mimir_proto::VaultSwap::Unknown, "vault.swap_unknown"),
    ] {
        tell_locking(&page, cx, with_swap(swap));
        assert_eq!(
            page.read_with(cx, |page, _| page.swap_says()),
            Some(mimir_ui::text(key, "en")),
            "{swap:?}"
        );
        for width in [NARROW, WIDE] {
            cx.simulate_resize(size(px(width), px(TALL)));
            assert!(shown(cx, "vault-swap"), "{swap:?} at {width}");
            let line = bounds(cx, "vault-swap");
            assert!(f32::from(line.right()) <= width, "fits at {width}");
            // Nothing is shut by it.
            assert!(shown(cx, "vault-master"), "{swap:?} at {width}");
        }
        assert!(!page.read_with(cx, |page, _| page.memory_shut()));
    }
    // Whether the key is in locked memory stands beside it (decision of 25
    // December 2026 on locked memory). Fails if `VaultPage::key_memory_says`
    // says nothing where the key could not be locked.
    assert_eq!(page.read_with(cx, |page, _| page.key_memory_says()), None);
    for (state, key) in [
        (
            mimir_proto::VaultKeyMemory::NotLockedLimit,
            "vault.key_memory_limit",
        ),
        (
            mimir_proto::VaultKeyMemory::NotLocked,
            "vault.key_memory_not_locked",
        ),
    ] {
        tell_locking(
            &page,
            cx,
            with_memory(VaultMemory {
                key_memory: state,
                ..PROTECTED
            }),
        );
        assert_eq!(
            page.read_with(cx, |page, _| page.key_memory_says()),
            Some(mimir_ui::text(key, "en")),
            "{state:?}"
        );
        assert!(shown(cx, "vault-key-memory"), "{state:?}");
        assert!(shown(cx, "vault-master"), "nothing is shut by it");
    }
    // What to do stands in the sentence, in both languages.
    for locale in ["de", "en"] {
        let says = mimir_ui::text("vault.swap_on_disk", locale);
        for part in ["dm-crypt", "crypttab", "zram", "hibernat"] {
            assert!(
                says.to_lowercase().contains(&part.to_lowercase()),
                "{part} in {locale}: {says}"
            );
        }
    }
}

/// While the memory is not protected the vault does not open by any way
/// in: no field for the master password, no key that opens, and the page
/// says why right under the state, in a narrow and a wide window. Only the
/// user's choice for this run opens it, and the page asks the owner for
/// that and opens nothing itself.
///
/// On the old code the page offered the master password as always.
#[gpui::test]
fn an_unprotected_memory_keeps_the_vault_shut_and_says_why(cx: &mut TestAppContext) {
    let ways = vec![master_way(), desk_key()];
    let (page, cx, events) = open_knowing(cx, locked_with(ways, Some(READY)), None);
    // Changed with finding M6 of the review of 25 December 2026: the field
    // was asked for here before anybody had said how the memory stands.
    assert!(!shown(cx, "vault-master"), "before the owner said anything");
    tell_locking(&page, cx, with_memory(DUMPABLE));
    assert!(page.read_with(cx, |page, _| page.memory_shut()));
    for width in [NARROW, WIDE] {
        cx.simulate_resize(size(px(width), px(TALL)));
        assert!(!shown(cx, "vault-master"), "at {width}");
        assert!(!shown(cx, "vault-unlock"), "at {width}");
        assert!(!shown(cx, "vault-way-open-1"), "no key opens at {width}");
        assert!(!shown(cx, "vault-change-password"), "at {width}");
        assert!(shown(cx, "vault-open-anyway"), "at {width}");
        assert_in_order(cx, &["vault-state", "vault-memory", "vault-ways"]);
        let action = bounds(cx, "vault-open-anyway");
        assert!(f32::from(action.right()) <= width, "fits at {width}");
    }
    // Which part did not hold, what an open vault holds there, what follows
    // from opening it anyway, that it is for this run, and the helper.
    let says = page.read_with(cx, |page, _| page.memory_says());
    for key in [
        "vault.memory_dumpable",
        "vault.memory_holds",
        "vault.memory_shut",
        "vault.memory_consequence",
        "vault.memory_this_run",
        "vault.memory_helper",
    ] {
        assert!(says.contains(&mimir_ui::text(key, "en")), "{key}: {says:?}");
    }
    assert!(!says.contains(&mimir_ui::text("vault.memory_core_file", "en")));
    let consequence = mimir_ui::text("vault.memory_consequence", "en");
    for part in ["other processes", "core dump", "systemd-coredump"] {
        assert!(consequence.contains(part), "{part}: {consequence}");
    }
    assert_eq!(
        mimir_ui::text("vault.memory_open_anyway", "de"),
        "Für diesen Lauf trotzdem öffnen"
    );

    // The choice: asked of the owner, and nothing opens by it here.
    click(cx, "vault-open-anyway");
    assert_eq!(
        events.borrow().last(),
        Some(&VaultPageEvent::OpenUnprotectedRequested)
    );
    assert!(!events
        .borrow()
        .iter()
        .any(|event| matches!(event, VaultPageEvent::UnlockRequested(_))));
    assert!(!shown(cx, "vault-master"), "shut until the owner says so");

    // The owner says the choice holds: the vault can be opened as always,
    // and the page still says that the memory is not protected.
    tell_locking(
        &page,
        cx,
        with_memory(VaultMemory {
            open_anyway: true,
            shut_by_start: false,
            ..DUMPABLE
        }),
    );
    assert!(!page.read_with(cx, |page, _| page.memory_shut()));
    assert!(shown(cx, "vault-memory"));
    assert!(!shown(cx, "vault-open-anyway"));
    let says = page.read_with(cx, |page, _| page.memory_says());
    assert!(says.contains(&mimir_ui::text("vault.memory_chosen", "en")));
    assert!(says.contains(&mimir_ui::text("vault.memory_helper", "en")));
    type_into(cx, "vault-master", MASTER);
    click(cx, "vault-unlock");
    assert_eq!(
        events.borrow().last(),
        Some(&VaultPageEvent::UnlockRequested(secret(MASTER)))
    );
}

/// Where the memory is protected nothing of it is said, and the vault
/// opens as always.
#[gpui::test]
fn a_protected_memory_is_not_spoken_of(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, locked_with(vec![master_way()], Some(READY)));
    tell_locking(&page, cx, with_memory(PROTECTED));
    assert!(!page.read_with(cx, |page, _| page.memory_shut()));
    assert!(page.read_with(cx, |page, _| page.memory_says()).is_empty());
    assert!(!shown(cx, "vault-memory"));
    assert!(!shown(cx, "vault-open-anyway"));
    assert!(shown(cx, "vault-master") && shown(cx, "vault-unlock"));
}

/// A vault set up is open: none is set up in an unprotected memory either,
/// and the page says why in the place of the fields. A missing limit for
/// core dumps is said in its own words.
#[gpui::test]
fn an_unprotected_memory_sets_no_vault_up(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, not_set_up());
    tell_locking(
        &page,
        cx,
        with_memory(VaultMemory {
            not_dumpable: true,
            no_core_file: false,
            open_anyway: false,
            shut_by_start: false,
            swap: mimir_proto::VaultSwap::None,
            key_memory: mimir_proto::VaultKeyMemory::Locked,
        }),
    );
    assert!(!shown(cx, "vault-set-up"));
    assert!(!shown(cx, "vault-master"));
    assert!(shown(cx, "vault-memory") && shown(cx, "vault-open-anyway"));
    let says = page.read_with(cx, |page, _| page.memory_says());
    assert!(says.contains(&mimir_ui::text("vault.memory_core_file", "en")));
    assert!(!says.contains(&mimir_ui::text("vault.memory_dumpable", "en")));
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
}

// Making the seals anew (`docs/SPEC.md`, "Siegel neu anlegen").

/// The page "AI" asks for the form; it says what it does and what holds
/// afterwards, asks for the way in once more, never sends on Enter, and
/// sends the proof only from its action. Narrow and wide.
#[gpui::test]
fn the_seals_are_made_anew_only_with_the_way_in_given_once_more(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, open_with(vec![master_way(), desk_key()], Some(READY)));
    assert!(!shown(cx, "vault-form-seals-anew"), "only when asked for");
    page.update(cx, |page, cx| page.open_seals_anew(cx));
    for width in [NARROW, WIDE] {
        cx.simulate_resize(size(px(width), px(TALL)));
        for part in [
            "vault-form-seals-anew",
            "vault-seals-anew-does",
            "vault-seals-anew-after",
            "vault-why-proof",
            "vault-proof-master",
            "vault-seals-anew-yes",
            "vault-seals-anew-no",
        ] {
            assert!(shown(cx, part), "{part} at {width}");
        }
        assert_in_order(
            cx,
            &[
                "vault-seals-anew-does",
                "vault-seals-anew-after",
                "vault-proof-master",
            ],
        );
        let yes = bounds(cx, "vault-seals-anew-yes");
        assert!(f32::from(yes.right()) <= width, "fits at {width}");
    }
    let asked = |events: &Events| {
        events
            .borrow()
            .iter()
            .any(|event| matches!(event, VaultPageEvent::SealsAnewRequested { .. }))
    };
    assert!(!asked(&events), "nothing is sent by opening it");

    // Without the way in nothing goes.
    click(cx, "vault-seals-anew-yes");
    assert!(!asked(&events));
    assert_eq!(
        problem(&page, cx),
        Some(mimir_ui::text("vault.problem_empty", "en"))
    );
    // Enter in the field sends nothing either.
    type_into(cx, "vault-proof-master", MASTER);
    cx.simulate_keystrokes("enter");
    assert!(!asked(&events));
    click(cx, "vault-seals-anew-yes");
    assert_eq!(
        events.borrow().last(),
        Some(&VaultPageEvent::SealsAnewRequested {
            proof: VaultProof::Master {
                master: secret(MASTER),
            },
        })
    );
    assert_eq!(typed_all(&page, cx).master, 0, "the field is empty again");

    // A wrong way in: said at its field, the form stays.
    refuse(&page, cx, VaultRefusal::WrongProof);
    assert_eq!(
        problem(&page, cx),
        Some(mimir_ui::text("vault.wrong_proof_master", "en"))
    );
    assert!(shown(cx, "vault-form-seals-anew"));

    // Done: the page says that every entry now waits on the page AI.
    type_into(cx, "vault-proof-master", MASTER);
    click(cx, "vault-seals-anew-yes");
    page.update(cx, |page, cx| page.seals_made_anew(cx));
    assert_eq!(
        done(&page, cx),
        Some(mimir_ui::text("vault.done_seals_anew", "en"))
    );
    assert!(!shown(cx, "vault-form-seals-anew"));
    for locale in ["en", "de"] {
        let after = mimir_ui::text("vault.seals_anew_after", locale);
        assert!(after.contains("KI") || after.contains("AI"), "{after}");
    }
}

/// The wish for the form waits until the owner says how the vault stands,
/// and is gone with a vault that is not open: a locked vault has no place
/// for it, and opening it later does not bring the form back by itself.
#[gpui::test]
fn the_form_for_new_seals_waits_for_an_open_vault_and_no_longer(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, VaultView::default());
    page.update(cx, |page, cx| page.open_seals_anew(cx));
    assert!(!shown(cx, "vault-form-seals-anew"));
    set(&page, cx, open_with(vec![master_way()], Some(READY)));
    assert!(
        shown(cx, "vault-form-seals-anew"),
        "opened once it is known"
    );
    click(cx, "vault-seals-anew-no");
    assert!(!shown(cx, "vault-form-seals-anew"));
    assert!(!events
        .borrow()
        .iter()
        .any(|event| matches!(event, VaultPageEvent::SealsAnewRequested { .. })));

    set(&page, cx, locked_with(vec![master_way()], Some(READY)));
    page.update(cx, |page, cx| page.open_seals_anew(cx));
    assert!(!shown(cx, "vault-form-seals-anew"));
    set(&page, cx, open_with(vec![master_way()], Some(READY)));
    assert!(
        !shown(cx, "vault-form-seals-anew"),
        "the wish went with the locked vault"
    );
}

/// Setting a vault up seals nothing by itself, and the entries that wait are
/// on another page: the page "Vault" says how many, and leads there.
///
/// Fails if the page is silent about them, if it says it while none waits or
/// while the vault is locked (then nothing can be told of them), or if the
/// way does not ask for the page "AI".
#[gpui::test]
fn the_page_says_what_waits_to_be_confirmed_and_leads_to_the_page_ai(cx: &mut TestAppContext) {
    let waiting = |view: VaultView| VaultView {
        to_confirm: 3,
        ..view
    };
    let (page, cx, events) = open(cx, unlocked());
    assert!(!shown(cx, "vault-to-confirm"), "none waits");
    set(&page, cx, waiting(locked()));
    assert!(!shown(cx, "vault-to-confirm"), "locked: not known");

    set(&page, cx, waiting(unlocked()));
    assert!(shown(cx, "vault-to-confirm"));
    events.borrow_mut().clear();
    click(cx, "vault-open-ai");
    assert_eq!(*events.borrow(), [VaultPageEvent::RightsRequested]);
}

/// The vault keeps the text of a profile's own shell settings, for the
/// question about a changed file. It is no secret of a profile and in no
/// list of them: the page names it all the same, or something would be in
/// the vault that its page is silent about.
///
/// Fails if the page does not name the profiles, or shows the name of one as
/// it came.
#[gpui::test]
fn the_page_names_the_shell_settings_the_vault_keeps(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, unlocked());
    assert!(!shown(cx, "vault-shell-settings"));
    let with = |kept: Vec<KeptRow>| VaultView {
        shell_settings: vec![mimir_ui::vault_page::KnownProfile {
            id: "p-lab".to_owned(),
            name: "Lab".to_owned(),
        }],
        ..in_state(VaultStatus::Unlocked, kept)
    };
    set(&page, cx, with(kept()));
    assert!(shown(cx, "vault-shell-settings"));
    // Also where nothing else is kept, and while the vault is locked.
    set(&page, cx, with(Vec::new()));
    assert!(shown(cx, "vault-shell-settings"));
    set(
        &page,
        cx,
        VaultView {
            status: Some(VaultStatus::Locked),
            ..with(kept())
        },
    );
    assert!(shown(cx, "vault-shell-settings"));
}

/// Block U1: the bar and the keys lead through the sections of this page too.
/// Fails when the bar is missing at some width, when the keyboard stays in the
/// field or on the control it was on, or when Tab does not lead into the
/// section.
#[gpui::test]
fn the_sections_are_reached_by_the_bar_and_the_keys(cx: &mut TestAppContext) {
    let ways = vec![master_way(), desk_key()];
    let (page, cx, events) = open(cx, open_with(ways, Some(READY)));
    for width in [500., 900., WIDE] {
        cx.simulate_resize(size(px(width), px(600.)));
        assert!(shown(cx, "vault-section-bar"), "{width}");
    }
    cx.focus(&page);
    let top = bounds(cx, "vault-delete-section");
    // To the last one: what deletes the vault.
    for _ in 0..12 {
        cx.simulate_keystrokes("ctrl-pagedown");
    }
    let there = bounds(cx, "vault-delete-section");
    assert!(there.top() < top.top(), "{there:?}, before {top:?}");
    cx.simulate_keystrokes("enter space");
    assert_eq!(*events.borrow(), [], "nothing was pressed unseen");
    click(cx, "vault-section-bar-previous");
    let back = bounds(cx, "vault-delete-section");
    assert!(back.top() >= there.top(), "{back:?}, before {there:?}");
}

/// `docs/SPEC.md`, "Jede Meldung lässt sich schließen": what is said under
/// the band has a control and a key. Fails without `close_problem`.
#[gpui::test]
fn what_is_said_under_the_band_can_be_closed(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, unlocked());
    // The click gives the page the keyboard, for the key below.
    click(cx, "vault-lock");
    refuse(&page, cx, VaultRefusal::Failed);
    click(cx, "vault-problem-close");
    assert!(!shown(cx, "vault-problem"));
    // It fails once more, and is said once more.
    refuse(&page, cx, VaultRefusal::Failed);
    assert!(shown(cx, "vault-problem"));
    cx.dispatch_action(mimir_ui::closing::CloseMessage);
    cx.run_until_parked();
    assert!(!shown(cx, "vault-problem"));
    let closed = cx.update(|_, cx| mimir_ui::closing::closed(cx).to_vec());
    assert_eq!(closed, [FAILED, FAILED]);
}
