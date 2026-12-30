//! The page "SSH": the list of profiles, the editor for one of them, and
//! what the page asks of its owner.
//!
//! Things are found by the names the page gives them and clicked where it
//! says they are, never at fixed pixel values. What a row or a problem says
//! is read from the page, which paints from the same values.
//!
//! The window of these tests is wide: the notes of the page stand in a rail
//! beside its main part. A test that wants them below the content makes the
//! window narrow first.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{
    point, px, size, Bounds, Context, Entity, Focusable, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, Pixels, Point, TestAppContext, VisualContext, VisualTestContext, Window,
};
use mimir_proto::ssh::{
    SshAuth, SshField, SshFieldProblem, SshJump, SshKey, SshProblem, SshProfile, SshPurpose,
    SshShell,
};
use mimir_proto::{SecretSlot, SecretText};
use mimir_ui::ssh_page::{
    self, address, parse_port, problem_text, KeptSecret, ProfileRow, SaveRequest, SshPage,
    SshPageEvent, SshView,
};

type Events = Rc<RefCell<Vec<SshPageEvent>>>;

/// Words that are plainly no secrets of anyone.
const PASSWORD: &str = "not-a-real-password";
const PASSPHRASE: &str = "not-a-real-passphrase";
const JUMP_PASSWORD: &str = "not-a-real-jump-password";

/// The window of the tests: wide enough for the rail, tall enough for the
/// whole editor.
const WIDE: (f32, f32) = (mimir_ui::page::WIDE_FROM + 286., 3000.);
/// As tall, and too narrow for the rail: the notes follow the content.
const NARROW: (f32, f32) = (mimir_ui::page::WIDE_FROM - 414., 3000.);
/// How wide a hairline is, in logical pixels.
const HAIRLINE: f32 = 1.;

/// A window with nothing but the page in it, tall enough for the whole
/// editor. The keyboard is nowhere until a test gives it to the page.
fn open(cx: &mut TestAppContext) -> (Entity<SshPage>, &mut VisualTestContext, Events) {
    cx.update(ssh_page::init);
    let (page, cx) = cx.add_window_view(|_window, cx| SshPage::new(cx));
    let events = Events::default();
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&page, move |_, event: &SshPageEvent, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
    });
    resize(cx, WIDE);
    (page, cx, events)
}

fn resize(cx: &mut VisualTestContext, (width, height): (f32, f32)) {
    cx.simulate_resize(size(px(width), px(height)));
}

/// A profile with a name and nothing special about it.
fn build_server() -> SshProfile {
    SshProfile {
        id: "p-build".into(),
        name: "Build server".into(),
        host: "build.example.org".into(),
        user: "deploy".into(),
        ..SshProfile::default()
    }
}

/// A profile that differs from the defaults in everything.
fn lab() -> SshProfile {
    SshProfile {
        id: "p-lab".into(),
        name: "Lab".into(),
        host: "10.0.3.7".into(),
        port: 2222,
        user: "ops".into(),
        auth: SshAuth::Key,
        key_path: "~/.ssh/lab".into(),
        jumps: vec![SshJump {
            host: "bastion.example.org".into(),
            port: 2200,
            user: "jump".into(),
            auth: SshAuth::Password,
            key_path: String::new(),
            ..SshJump::default()
        }],
        tmux: true,
        agent_host: true,
        layout_on_host: true,
        shell: SshShell::Own,
        shell_settings: "~/.bashrc".into(),
        clipboard_write: true,
        secret_source: Some("vault".into()),
        hooks: true,
        hooks_declined: true,
        hooks_check: false,
        // Left as an old profile has it: the kinds have tests of their own.
        purpose: None,
        hooks_record: Default::default(),
        agents: Default::default(),
        login: Default::default(),
        other_keys: None,
        approval_sets: Vec::new(),
        hooks_mode: Default::default(),
        bar_set: None,
    }
}

/// A profile without a name.
fn pi() -> SshProfile {
    SshProfile {
        id: "p-pi".into(),
        host: "raspberrypi".into(),
        user: "pi".into(),
        ..SshProfile::default()
    }
}

/// A profile that logs in with a password.
fn with_password() -> SshProfile {
    SshProfile {
        id: "p-pw".into(),
        name: "Old box".into(),
        host: "old.example.org".into(),
        user: "admin".into(),
        auth: SshAuth::Password,
        ..SshProfile::default()
    }
}

fn list(page: &Entity<SshPage>, cx: &mut VisualTestContext, profiles: Vec<SshProfile>) {
    page.update(cx, |page, cx| page.set_profiles(profiles, Vec::new(), cx));
}

/// Does to the page what its owner does with a window at hand.
fn with_window<R>(
    page: &Entity<SshPage>,
    cx: &mut VisualTestContext,
    act: impl FnOnce(&mut SshPage, &mut Window, &mut Context<SshPage>) -> R,
) -> R {
    cx.update(|window, cx| page.update(cx, |page, cx| act(page, window, cx)))
}

fn view(page: &Entity<SshPage>, cx: &mut VisualTestContext) -> SshView {
    page.read_with(cx, |page, _| page.view())
}

fn rows(page: &Entity<SshPage>, cx: &mut VisualTestContext) -> Vec<ProfileRow> {
    page.read_with(cx, |page, _| page.rows())
}

/// The profile that Save would send.
fn draft(page: &Entity<SshPage>, cx: &mut VisualTestContext) -> SshProfile {
    page.read_with(cx, |page, cx| page.draft(cx))
        .expect("the editor is open and its ports are numbers")
}

/// What was typed as a secret, for a test to compare.
fn typed_secret(secret: &Option<SecretText>) -> Option<&str> {
    secret.as_ref().map(SecretText::expose)
}

fn field(page: &Entity<SshPage>, cx: &mut VisualTestContext, field: SshField) -> String {
    page.read_with(cx, |page, cx| page.field_text(field, cx))
}

fn problems(page: &Entity<SshPage>, cx: &mut VisualTestContext) -> Vec<SshFieldProblem> {
    page.read_with(cx, |page, _| page.problems())
}

fn unsaved(page: &Entity<SshPage>, cx: &mut VisualTestContext) -> bool {
    page.read_with(cx, |page, cx| page.has_unsaved_changes(cx))
}

/// Whether the keyboard is on the page or on something in it.
fn has_keyboard(page: &Entity<SshPage>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| page.focus_handle(cx).contains_focused(window, cx))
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

/// A point on the text of a row, away from its buttons: the middle of its
/// address.
fn on_the_text(cx: &mut VisualTestContext, row: usize) -> Point<Pixels> {
    bounds(cx, &format!("ssh-address-{row}")).center()
}

/// Clicks into a field of the editor and types this in the place of what
/// it holds. `name` is the name of the field without its prefix.
fn type_into(cx: &mut VisualTestContext, name: &str, text: &str) {
    click(cx, &format!("ssh-field-{name}"));
    cx.simulate_keystrokes("ctrl-a");
    if text.is_empty() {
        cx.simulate_keystrokes("backspace");
    } else {
        cx.simulate_input(text);
    }
}

/// What the page asked to have saved.
fn saved(events: &Events) -> Vec<SaveRequest> {
    events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            SshPageEvent::SaveRequested(request) => Some(request.clone()),
            _ => None,
        })
        .collect()
}

fn missing(field: SshField) -> SshFieldProblem {
    SshFieldProblem {
        field,
        problem: SshProblem::Missing,
    }
}

fn invalid(field: SshField) -> SshFieldProblem {
    SshFieldProblem {
        field,
        problem: SshProblem::Invalid,
    }
}

/// Whether the first thing was painted wholly above the second.
fn above(first: Bounds<Pixels>, second: Bounds<Pixels>) -> bool {
    first.bottom() <= second.top()
}

fn within(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    inner.top() >= outer.top() && inner.bottom() <= outer.bottom()
}

/// Whether the first thing was painted wholly left of the second.
fn left_of(first: Bounds<Pixels>, second: Bounds<Pixels>) -> bool {
    first.right() <= second.left()
}

/// Whether one thing lies in another, from side to side as well.
fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    within(inner, outer) && inner.left() >= outer.left() && inner.right() <= outer.right()
}

/// The height of the tallest rectangle the frame fills, in logical pixels.
/// A hairline does not count: the line between the main part and the rail
/// is as tall as the page and one pixel wide, which is no area to speak of.
fn tallest_rectangle(cx: &mut VisualTestContext) -> f32 {
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .filter(|quad| quad.bounds.size.width.0 / scale > HAIRLINE)
            .map(|quad| quad.bounds.size.height.0 / scale)
            .fold(0., f32::max)
    })
}

// Without a window.

#[test]
fn an_address_is_user_host_and_port() {
    assert_eq!(
        address("deploy", "build.example.org", 22),
        "deploy@build.example.org:22"
    );
    assert_eq!(address("ops", "10.0.3.7", 2222), "ops@10.0.3.7:2222");
    // Without a user there is no sign for one.
    assert_eq!(address("", "build.example.org", 22), "build.example.org:22");
    // The colons of an IPv6 address are not those of the port.
    assert_eq!(address("ops", "fd00::7", 22), "ops@[fd00::7]:22");
}

#[test]
fn a_port_is_a_number_from_1_to_65535() {
    assert_eq!(parse_port("22"), Ok(22));
    assert_eq!(parse_port("1"), Ok(1));
    assert_eq!(parse_port("65535"), Ok(65535));

    assert_eq!(parse_port(""), Err(SshProblem::Missing));
    for wrong in [
        "0", "65536", "70000", "22a", " 22", "+22", "-1", "2.2", "٢٢",
    ] {
        assert_eq!(parse_port(wrong), Err(SshProblem::Invalid), "{wrong:?}");
    }
}

#[test]
fn the_debug_output_of_a_save_request_does_not_contain_the_secrets() {
    let request = SaveRequest {
        profile: lab(),
        secret: Some(SecretText::new(PASSPHRASE.to_owned())),
        jump_secrets: vec![(SecretSlot::Jump, SecretText::new(JUMP_PASSWORD.to_owned()))],
    };
    let event = SshPageEvent::SaveRequested(request.clone());

    for printed in [
        format!("{request:?}"),
        format!("{request:#?}"),
        format!("{event:?}"),
        format!("{event:#?}"),
    ] {
        assert!(!printed.contains(PASSPHRASE), "{printed}");
        assert!(!printed.contains(JUMP_PASSWORD), "{printed}");
        assert!(!printed.contains("not-a-real"), "{printed}");
        // The profile is no secret, and that there is a secret is none.
        assert!(printed.contains("bastion.example.org"), "{printed}");
        assert!(printed.contains("Some(\u{2026})"), "{printed}");
    }

    let without = SaveRequest {
        profile: build_server(),
        secret: None,
        jump_secrets: Vec::new(),
    };
    assert!(format!("{without:?}").contains("secret: None"));
}

#[test]
fn every_text_of_the_page_exists_in_german_and_english() {
    // The keys are read from the code of the page, so that none is
    // forgotten here.
    // The whole page, in whatever files it is: its own and every part below
    // the directory of its name (finding TQ-5: only `ssh_page.rs` was read, so
    // a text used in a part of the page was not looked for). To see it
    // fail: use a key in a part of the page that only one language has.
    let source = mimir_testkit::sources::module_code("mimir-ui", "ssh_page");
    let keys: BTreeSet<String> = source
        .split("t!(\"ssh.")
        .skip(1)
        .filter_map(|rest| rest.split_once('"'))
        .map(|(name, _)| format!("ssh.{name}"))
        .collect();
    assert!(keys.len() > 50, "the keys of the page were found: {keys:?}");

    for key in &keys {
        for locale in ["de", "en"] {
            let text = mimir_ui::text(key, locale);
            assert!(
                text != *key && !text.is_empty(),
                "{key} is missing in {locale}"
            );
        }
    }
}

#[test]
fn the_texts_say_what_happens_in_both_languages() {
    assert_eq!(mimir_ui::text("ssh.connect", "en"), "Connect");
    assert_eq!(mimir_ui::text("ssh.connect", "de"), "Verbinden");
    assert_eq!(
        mimir_ui::text("ssh.delete_question", "en"),
        "Really delete?"
    );
    assert_eq!(
        mimir_ui::text("ssh.delete_question", "de"),
        "Wirklich löschen?"
    );
    assert_eq!(
        mimir_ui::text("ssh.discard_question", "de"),
        "Änderungen verwerfen?"
    );
    assert_eq!(mimir_ui::text("ssh.auth_key", "de"), "Schlüsseldatei");
    // What becomes of the programs when the connection ends: one text for
    // each of the two states.
    assert_eq!(mimir_ui::text("ssh.session_kept", "en"), "Kept in tmux");
    assert_eq!(mimir_ui::text("ssh.session_kept", "de"), "Bleibt in tmux");
    assert_eq!(
        mimir_ui::text("ssh.session_ends", "en"),
        "Ends with the connection"
    );
    assert_eq!(
        mimir_ui::text("ssh.session_ends", "de"),
        "Endet mit der Verbindung"
    );
    // The band of the editor names the profile that is edited.
    for locale in ["de", "en"] {
        let title = mimir_ui::text("ssh.edit_named", locale);
        assert!(title.contains("%{name}"), "{locale}: {title}");
    }
}

#[test]
fn a_problem_is_said_in_words() {
    // The tests run in English.
    assert_eq!(problem_text(missing(SshField::Host)), "A host is needed");
    assert_eq!(
        problem_text(missing(SshField::JumpHost)),
        "A host is needed"
    );
    assert_eq!(
        problem_text(missing(SshField::KeyPath)),
        "A key file is needed"
    );
    assert_eq!(
        problem_text(SshFieldProblem {
            field: SshField::Host,
            problem: SshProblem::TooLong { max: 253 },
        }),
        "At most 253 characters"
    );
    assert_eq!(
        problem_text(invalid(SshField::Port)),
        "A number from 1 to 65535"
    );
    assert_eq!(
        problem_text(invalid(SshField::Host)),
        "Only letters, digits, dots, dashes and underscores, or an IP address"
    );
}

// The list.

#[gpui::test]
fn the_list_shows_the_profiles_in_order_with_label_address_and_jump_host(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    list(&page, cx, vec![build_server(), lab(), pi()]);
    assert_eq!(view(&page, cx), SshView::List);

    let rows = rows(&page, cx);
    let labels: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(labels, ["Build server", "Lab", "pi@raspberrypi"]);
    let addresses: Vec<&str> = rows.iter().map(|row| row.address.as_str()).collect();
    assert_eq!(
        addresses,
        [
            "deploy@build.example.org:22",
            "ops@10.0.3.7:2222",
            "pi@raspberrypi:22"
        ]
    );
    assert_eq!(rows[0].via, None);
    assert_eq!(
        rows[1].via.as_deref(),
        Some("via jump@bastion.example.org:2200")
    );
    assert_eq!(rows[2].via, None);

    // One row each, one under the other, and none beyond the list.
    let painted: Vec<Bounds<Pixels>> = (0..3)
        .map(|row| bounds(cx, &format!("ssh-row-{row}")))
        .collect();
    for pair in painted.windows(2) {
        assert!(above(pair[0], pair[1]), "{pair:?}");
    }
    assert!(!shown(cx, "ssh-row-3"));
    assert!(!shown(cx, "ssh-empty"));
    // Every row offers the three things to do, in this order.
    for (row, painted) in painted.iter().enumerate() {
        let actions =
            ["connect", "edit", "delete"].map(|action| bounds(cx, &format!("ssh-{action}-{row}")));
        for action in actions {
            assert!(inside(action, *painted), "{action:?} in {painted:?}");
        }
        assert!(left_of(actions[0], actions[1]) && left_of(actions[1], actions[2]));
    }
    // A new profile is offered in the band, above the list.
    let band = bounds(cx, "ssh-band");
    assert!(inside(bounds(cx, "ssh-new"), band));
    assert!(above(band, painted[0]));
}

#[gpui::test]
fn the_list_is_a_table_with_every_column_under_its_name(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    list(&page, cx, vec![build_server(), lab(), pi()]);

    // The names of the columns are the first thing under the band.
    let band = bounds(cx, "ssh-band");
    let columns = ["name", "address", "login", "session"];
    let heads = columns.map(|column| bounds(cx, &format!("ssh-head-{column}")));
    for head in heads {
        assert!(above(band, head), "{head:?} under {band:?}");
        assert!(above(head, bounds(cx, "ssh-row-0")));
    }
    for pair in heads.windows(2) {
        assert!(left_of(pair[0], pair[1]), "{pair:?}");
    }
    // In every row each cell starts where the name of its column starts.
    for row in 0..3 {
        let painted = bounds(cx, &format!("ssh-row-{row}"));
        for (column, head) in columns.iter().zip(heads) {
            let cell = bounds(cx, &format!("ssh-{column}-{row}"));
            assert_eq!(cell.left(), head.left(), "{column} of row {row}");
            assert_eq!(cell.size.width, head.size.width, "{column} of row {row}");
            assert!(inside(cell, painted), "{cell:?} in {painted:?}");
        }
    }
}

#[gpui::test]
fn a_row_says_how_it_logs_in_and_what_becomes_of_its_programs(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    let without_tmux = SshProfile {
        id: "p-bare".into(),
        tmux: false,
        ..with_password()
    };
    list(&page, cx, vec![build_server(), lab(), without_tmux]);

    let rows = rows(&page, cx);
    let logins: Vec<&str> = rows.iter().map(|row| row.login.as_str()).collect();
    assert_eq!(logins, ["SSH agent", "Key file", "Password"]);
    let sessions: Vec<&str> = rows.iter().map(|row| row.session.as_str()).collect();
    assert_eq!(
        sessions,
        ["Kept in tmux", "Kept in tmux", "Ends with the connection"]
    );
    let kept: Vec<bool> = rows.iter().map(|row| row.keeps_session).collect();
    assert_eq!(kept, [true, true, false]);
    // Both are cells of the row.
    for row in 0..3 {
        let painted = bounds(cx, &format!("ssh-row-{row}"));
        for column in ["login", "session"] {
            let cell = bounds(cx, &format!("ssh-{column}-{row}"));
            assert!(inside(cell, painted), "{cell:?} in {painted:?}");
        }
    }
}

#[gpui::test]
fn a_narrow_window_gives_a_row_more_lines_and_cuts_nothing_off(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    list(&page, cx, vec![build_server(), lab(), pi()]);
    let parts = [
        "name", "address", "login", "session", "connect", "edit", "delete",
    ];

    for width in [900., 640.] {
        resize(cx, (width, 2400.));
        let main = bounds(cx, "ssh-main");
        for row in 0..3 {
            let painted = bounds(cx, &format!("ssh-row-{row}"));
            assert!(inside(painted, main), "{painted:?} in {main:?}");
            for part in parts {
                let part = bounds(cx, &format!("ssh-{part}-{row}"));
                assert!(inside(part, painted), "{width}: {part:?} in {painted:?}");
            }
        }
        // The names of the columns break as the rows do: each still stands
        // over its column.
        for column in ["name", "address", "login", "session"] {
            let head = bounds(cx, &format!("ssh-head-{column}"));
            assert!(inside(head, main), "{width}: {head:?} in {main:?}");
            for row in 0..3 {
                let cell = bounds(cx, &format!("ssh-{column}-{row}"));
                assert_eq!(cell.left(), head.left(), "{width}: {column} of row {row}");
            }
        }
    }
    assert_eq!(rows(&page, cx).len(), 3);
}

#[gpui::test]
fn the_band_is_the_head_of_the_page_and_holds_what_can_be_done_with_it(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);

    // The band is the first thing of the page and as wide as the page.
    let room = bounds(cx, "ssh-page");
    let band = bounds(cx, "ssh-band");
    assert_eq!(band.top(), room.top());
    assert_eq!((band.left(), band.right()), (room.left(), room.right()));
    // In it: the action for a new profile and, last, the way back.
    let new = bounds(cx, "ssh-new");
    let back = bounds(cx, "ssh-back");
    assert!(inside(new, band) && inside(back, band));
    assert!(left_of(new, back), "the way back is last");
    // The main part starts right under it, and with the content.
    let main = bounds(cx, "ssh-main");
    assert_eq!(main.top(), band.bottom());
    assert!(inside(bounds(cx, "ssh-head-name"), main));

    // The editor has the same band with its own actions: Save, Cancel and
    // the way back.
    click(cx, "ssh-edit-1");
    assert_eq!(view(&page, cx), SshView::Editor);
    assert_eq!(bounds(cx, "ssh-band"), band, "the band stays where it is");
    let [save, cancel, back] = ["ssh-save", "ssh-cancel", "ssh-back"].map(|name| bounds(cx, name));
    assert!(inside(save, band) && inside(cancel, band) && inside(back, band));
    assert!(left_of(save, cancel) && left_of(cancel, back));
    assert!(!shown(cx, "ssh-new"));
    assert!(above(band, bounds(cx, "ssh-field-name")));
}

#[gpui::test]
fn the_notes_stand_beside_the_content_in_a_wide_window_and_below_it_in_a_narrow_one(
    cx: &mut TestAppContext,
) {
    let (page, cx, _events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);

    // Wide: the notes are a rail at the right of the main part, from the
    // band down. They push nothing of the list down.
    let band = bounds(cx, "ssh-band");
    let main = bounds(cx, "ssh-main");
    let notes = bounds(cx, "ssh-notes");
    assert!(left_of(main, notes), "{main:?} beside {notes:?}");
    assert_eq!(notes.top(), band.bottom());
    assert_eq!(notes.top(), main.top());
    let first_row = bounds(cx, "ssh-row-0");

    // Narrow: the same notes are the last of the main part, under the list.
    resize(cx, NARROW);
    let main = bounds(cx, "ssh-main");
    let notes = bounds(cx, "ssh-notes");
    assert!(inside(notes, main), "{notes:?} in {main:?}");
    assert!(above(bounds(cx, "ssh-row-1"), notes));
    assert_eq!(
        bounds(cx, "ssh-row-0").top(),
        first_row.top(),
        "the list starts where it started"
    );

    // The editor does the same with its own notes.
    click(cx, "ssh-edit-0");
    let main = bounds(cx, "ssh-main");
    let notes = bounds(cx, "ssh-notes");
    assert!(inside(notes, main), "{notes:?} in {main:?}");
    assert!(above(bounds(cx, "ssh-shell-own"), notes));
    let first_field = bounds(cx, "ssh-field-name");

    resize(cx, WIDE);
    let main = bounds(cx, "ssh-main");
    let notes = bounds(cx, "ssh-notes");
    assert!(left_of(main, notes), "{main:?} beside {notes:?}");
    assert_eq!(notes.top(), main.top());
    assert_eq!(bounds(cx, "ssh-field-name").top(), first_field.top());
    assert_eq!(view(&page, cx), SshView::Editor);
}

#[gpui::test]
fn a_jump_host_without_a_user_of_its_own_is_shown_with_the_user_of_the_target(
    cx: &mut TestAppContext,
) {
    let (page, cx, _events) = open(cx);
    let mut profile = lab();
    for jump in &mut profile.jumps {
        jump.user = String::new();
    }
    list(&page, cx, vec![profile]);

    assert_eq!(
        rows(&page, cx)[0].via.as_deref(),
        Some("via ops@bastion.example.org:2200")
    );
}

#[gpui::test]
fn an_empty_list_invites_to_create_a_profile(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    assert!(rows(&page, cx).is_empty());

    // The invitation stands where the list would: in the main part, under
    // the band. The action for a new profile is in it and nowhere else.
    let invitation = bounds(cx, "ssh-empty");
    let new = bounds(cx, "ssh-new");
    assert!(
        inside(new, invitation),
        "the action belongs to the invitation: {new:?} in {invitation:?}"
    );
    assert!(inside(invitation, bounds(cx, "ssh-main")));
    assert!(above(bounds(cx, "ssh-band"), invitation));
    assert!(!shown(cx, "ssh-row-0") && !shown(cx, "ssh-head-name"));

    click(cx, "ssh-new");

    assert_eq!(view(&page, cx), SshView::Editor);
    assert_eq!(*events.borrow(), [], "the owner is asked for nothing yet");
}

#[gpui::test]
fn the_profiles_of_the_old_mimir_can_be_asked_for_from_the_empty_list(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    assert!(rows(&page, cx).is_empty());

    // Whoever comes from the old Mimir has profiles already: the offer to
    // take them over stands in the invitation, beside the new profile.
    let import = bounds(cx, "ssh-import");
    assert!(inside(import, bounds(cx, "ssh-empty")));
    // Its words take another line in a narrow page with a large text; seen on
    // 29 December 2026 to run out of the window.
    let large = mimir_ui::theme::TextSize::from_pixels(20).expect("a step");
    cx.update(|window, _| mimir_ui::theme::apply_text_size(large, window));
    cx.simulate_resize(size(px(250.), px(2000.)));
    cx.run_until_parked();
    let import = bounds(cx, "ssh-import");
    assert!(inside(import, bounds(cx, "ssh-main")), "{import:?}");
    // And the words stay inside the frame: on 30 December 2026 the frame
    // stood in the page and the words ran out of it and out of the window.
    let words = bounds(cx, "ssh-import-words");
    assert!(inside(words, import), "{words:?} in {import:?}");

    click(cx, "ssh-import");

    // The page takes nothing itself: the owner is asked.
    assert_eq!(*events.borrow(), [SshPageEvent::ImportRequested]);
    assert_eq!(view(&page, cx), SshView::List);
}

#[gpui::test]
fn the_profiles_of_the_old_mimir_can_be_asked_for_under_the_list_as_well(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);

    // Under the rows, in the main part: not among the actions of a row
    // and not in the band, it is a thing done once.
    let import = bounds(cx, "ssh-import");
    assert!(inside(import, bounds(cx, "ssh-main")));
    assert!(above(bounds(cx, "ssh-row-1"), import));
    assert!(!inside(import, bounds(cx, "ssh-band")));

    click(cx, "ssh-import");

    assert_eq!(*events.borrow(), [SshPageEvent::ImportRequested]);
}

#[gpui::test]
fn a_click_on_connect_asks_for_a_connection_to_that_profile(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab(), pi()]);

    click(cx, "ssh-connect-1");

    assert_eq!(
        *events.borrow(),
        [SshPageEvent::ConnectRequested { id: "p-lab".into() }]
    );
    assert!(
        !has_keyboard(&page, cx),
        "where the keyboard goes is up to the owner"
    );
}

#[gpui::test]
fn enter_on_the_row_with_the_keyboard_connects(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab(), pi()]);

    // The keyboard comes to the page and goes on to the first row.
    cx.focus(&page);
    cx.simulate_keystrokes("enter");
    assert_eq!(
        *events.borrow(),
        [SshPageEvent::ConnectRequested {
            id: "p-build".into()
        }]
    );

    // The arrow keys go from row to row; Space presses as Enter does.
    cx.simulate_keystrokes("down down space up enter");
    assert_eq!(
        events.borrow()[1..],
        [
            SshPageEvent::ConnectRequested { id: "p-pi".into() },
            SshPageEvent::ConnectRequested { id: "p-lab".into() }
        ]
    );
}

#[gpui::test]
fn a_double_click_on_a_row_connects_and_a_single_click_does_not(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);

    let text = on_the_text(cx, 1);
    cx.simulate_click(text, Modifiers::none());
    assert_eq!(*events.borrow(), []);
    assert!(has_keyboard(&page, cx), "the click brings the keyboard");

    let text = on_the_text(cx, 0);
    double_click_at(cx, text);
    assert_eq!(
        *events.borrow(),
        [SshPageEvent::ConnectRequested {
            id: "p-build".into()
        }]
    );
}

#[gpui::test]
fn a_connecting_profile_says_so_and_offers_no_connect(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);

    page.update(cx, |page, cx| page.set_connecting("p-lab", true, cx));

    assert!(rows(&page, cx)[1].connecting);
    assert!(!rows(&page, cx)[0].connecting);
    assert!(shown(cx, "ssh-connecting-1"));
    assert!(!shown(cx, "ssh-connect-1"));
    assert!(shown(cx, "ssh-connect-0"), "the other row is as it was");
    // Editing and deleting stay.
    assert!(shown(cx, "ssh-edit-1") && shown(cx, "ssh-delete-1"));

    // Neither a key nor a double click connects a second time.
    cx.focus(&page);
    cx.simulate_keystrokes("down enter space");
    let text = on_the_text(cx, 1);
    double_click_at(cx, text);
    assert_eq!(*events.borrow(), []);

    page.update(cx, |page, cx| page.set_connecting("p-lab", false, cx));
    assert!(shown(cx, "ssh-connect-1"));
    assert!(!shown(cx, "ssh-connecting-1"));
    click(cx, "ssh-connect-1");
    assert_eq!(
        *events.borrow(),
        [SshPageEvent::ConnectRequested { id: "p-lab".into() }]
    );
}

#[gpui::test]
fn delete_asks_in_place_and_only_the_second_click_deletes(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);
    let asked_from = bounds(cx, "ssh-row-1");

    click(cx, "ssh-delete-1");

    assert_eq!(*events.borrow(), [], "the first click only asks");
    assert!(rows(&page, cx)[1].asks_delete);
    assert!(!rows(&page, cx)[0].asks_delete);
    // The question stands where the actions of the row were, in the room
    // the row kept for it: nothing moves.
    let row = bounds(cx, "ssh-row-1");
    assert_eq!(row, asked_from, "the row is where it was");
    for answer in ["ssh-delete-yes-1", "ssh-delete-no-1"] {
        let answer = bounds(cx, answer);
        assert!(inside(answer, row), "{answer:?} in {row:?}");
    }
    for gone in ["ssh-connect-1", "ssh-edit-1", "ssh-delete-1"] {
        assert!(!shown(cx, gone), "{gone} makes room for the question");
    }
    assert!(shown(cx, "ssh-delete-0"), "the other row is as it was");

    click(cx, "ssh-delete-yes-1");

    assert_eq!(
        *events.borrow(),
        [SshPageEvent::DeleteRequested { id: "p-lab".into() }]
    );
    assert!(!rows(&page, cx)[1].asks_delete, "the question is answered");
}

#[gpui::test]
fn keep_takes_the_question_back(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);

    click(cx, "ssh-delete-0");
    assert!(rows(&page, cx)[0].asks_delete);
    click(cx, "ssh-delete-no-0");

    assert!(!rows(&page, cx)[0].asks_delete);
    assert!(shown(cx, "ssh-delete-0") && shown(cx, "ssh-connect-0"));
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn the_keyboard_goes_to_the_answer_that_keeps(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);

    // Enter twice is no way to delete something.
    click(cx, "ssh-delete-0");
    cx.simulate_keystrokes("enter");

    assert!(!rows(&page, cx)[0].asks_delete);
    assert_eq!(*events.borrow(), []);

    // The other answer is one step back.
    click(cx, "ssh-delete-0");
    cx.simulate_keystrokes("shift-tab enter");
    assert_eq!(
        *events.borrow(),
        [SshPageEvent::DeleteRequested {
            id: "p-build".into()
        }]
    );
}

#[gpui::test]
fn escape_takes_the_question_back_before_it_leaves_the_page(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);
    click(cx, "ssh-delete-1");

    cx.simulate_keystrokes("escape");

    assert!(!rows(&page, cx)[1].asks_delete);
    assert_eq!(*events.borrow(), [], "the page is not left by that");
    assert!(shown(cx, "ssh-delete-1"));

    cx.simulate_keystrokes("escape");
    assert_eq!(*events.borrow(), [SshPageEvent::Closed]);
}

#[gpui::test]
fn moving_on_takes_the_question_back(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);

    // With the keyboard.
    click(cx, "ssh-delete-0");
    cx.simulate_keystrokes("tab");
    assert!(!rows(&page, cx)[0].asks_delete);

    // With the pointer, on another row.
    click(cx, "ssh-delete-0");
    assert!(rows(&page, cx)[0].asks_delete);
    let text = on_the_text(cx, 1);
    cx.simulate_click(text, Modifiers::none());
    assert!(!rows(&page, cx)[0].asks_delete);

    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn the_question_is_about_a_profile_and_not_about_a_place_in_the_list(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);
    click(cx, "ssh-delete-1");

    // The list changes under the question: the profile is first now.
    list(&page, cx, vec![lab(), build_server()]);

    assert!(rows(&page, cx)[0].asks_delete);
    assert!(!rows(&page, cx)[1].asks_delete);
    click(cx, "ssh-delete-yes-0");
    assert_eq!(
        *events.borrow(),
        [SshPageEvent::DeleteRequested { id: "p-lab".into() }]
    );
}

#[gpui::test]
fn a_question_about_a_profile_that_is_gone_is_gone_with_it(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);
    click(cx, "ssh-delete-1");

    list(&page, cx, vec![build_server()]);

    assert_eq!(rows(&page, cx).len(), 1);
    assert!(!rows(&page, cx)[0].asks_delete);
    assert!(!shown(cx, "ssh-delete-yes-0") && !shown(cx, "ssh-delete-yes-1"));
    assert_eq!(*events.borrow(), []);
    // The keyboard is not left on an answer that is not there.
    assert!(has_keyboard(&page, cx));
    cx.simulate_keystrokes("escape");
    assert_eq!(*events.borrow(), [SshPageEvent::Closed]);
}

#[gpui::test]
fn the_list_says_in_one_line_that_secrets_are_kept_in_the_file(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    list(&page, cx, vec![build_server()]);
    assert!(!shown(cx, "ssh-secrets-in-file"));

    page.update(cx, |page, cx| page.set_secrets_in_file(true, cx));

    // It is one of the notes: beside the list in a wide window.
    let note = bounds(cx, "ssh-secrets-in-file");
    assert!(inside(note, bounds(cx, "ssh-notes")));
    assert!(left_of(bounds(cx, "ssh-row-0"), note));

    // In a narrow one it stands under the list.
    resize(cx, NARROW);
    let note = bounds(cx, "ssh-secrets-in-file");
    assert!(inside(note, bounds(cx, "ssh-notes")));
    assert!(
        above(bounds(cx, "ssh-row-0"), note),
        "it stands under the list"
    );

    page.update(cx, |page, cx| page.set_secrets_in_file(false, cx));
    assert!(!shown(cx, "ssh-secrets-in-file"));
    resize(cx, WIDE);
    assert!(!shown(cx, "ssh-secrets-in-file"));
}

// Leaving the page.

#[gpui::test]
fn the_way_back_asks_for_the_panes_and_does_not_take_the_keyboard(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);

    click(cx, "ssh-back");

    assert_eq!(*events.borrow(), [SshPageEvent::Closed]);
    assert!(
        !has_keyboard(&page, cx),
        "where the keyboard goes is up to the owner"
    );
}

#[gpui::test]
fn escape_in_the_list_asks_for_the_panes(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server()]);

    // While the keyboard is elsewhere, Escape is not for the page.
    cx.simulate_keystrokes("escape");
    assert_eq!(*events.borrow(), []);

    cx.focus(&page);
    cx.simulate_keystrokes("escape");
    assert_eq!(*events.borrow(), [SshPageEvent::Closed]);
}

#[gpui::test]
fn a_click_beside_everything_brings_the_keyboard_to_the_page(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    assert!(!has_keyboard(&page, cx));
    let room = bounds(cx, "ssh-page");

    cx.simulate_click(
        point(room.right() - px(20.), room.bottom() - px(20.)),
        Modifiers::none(),
    );

    assert!(has_keyboard(&page, cx));
    assert_eq!(*events.borrow(), []);
    // It went on to the one thing an empty list has to offer.
    cx.simulate_keystrokes("enter");
    assert_eq!(view(&page, cx), SshView::Editor);
}

// The editor.

#[gpui::test]
fn new_profile_opens_the_editor_with_the_defaults(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server()]);

    click(cx, "ssh-new");

    assert_eq!(view(&page, cx), SshView::Editor);
    let profile = draft(&page, cx);
    assert_eq!(profile, SshProfile::default());
    assert_eq!(profile.port, 22);
    assert_eq!(profile.auth, SshAuth::Agent);
    assert!(profile.tmux);
    assert!(!profile.clipboard_write, "the clipboard is asked for");
    assert!(profile.jumps.is_empty());
    assert_eq!(field(&page, cx, SshField::Port), "22");
    assert_eq!(field(&page, cx, SshField::Name), "");
    assert!(!unsaved(&page, cx));
    assert_eq!(*events.borrow(), []);

    // The fields stand in the order of the page, and the list is gone.
    let order =
        ["name", "host", "port", "user"].map(|name| bounds(cx, &format!("ssh-field-{name}")));
    for pair in order.windows(2) {
        assert!(above(pair[0], pair[1]), "{pair:?}");
    }
    assert!(above(order[3], bounds(cx, "ssh-auth-agent")));
    assert!(above(
        bounds(cx, "ssh-auth-agent"),
        bounds(cx, "ssh-shell-own")
    ));
    // Save is in the band, above the first field and always at hand.
    let band = bounds(cx, "ssh-band");
    assert!(inside(bounds(cx, "ssh-save"), band));
    assert!(above(band, order[0]));
    assert!(!shown(cx, "ssh-row-0") && !shown(cx, "ssh-new"));
    // Every field starts at the same place, beside the column of the names.
    for field in order {
        assert_eq!(field.left(), order[0].left(), "{field:?}");
    }
}

#[gpui::test]
fn the_owner_can_open_the_editor_for_a_new_profile_or_for_one_it_names(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);

    with_window(&page, cx, |page, window, cx| page.new_profile(window, cx));
    assert_eq!(view(&page, cx), SshView::Editor);
    assert_eq!(draft(&page, cx), SshProfile::default());

    with_window(&page, cx, |page, window, cx| {
        page.edit_profile("p-lab", window, cx)
    });
    assert_eq!(draft(&page, cx), lab());

    // A profile that is not there opens nothing.
    click(cx, "ssh-cancel");
    assert_eq!(view(&page, cx), SshView::List);
    with_window(&page, cx, |page, window, cx| {
        page.edit_profile("p-nobody", window, cx)
    });
    assert_eq!(view(&page, cx), SshView::List);
}

#[gpui::test]
fn editing_fills_the_fields_from_the_profile(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);

    click(cx, "ssh-edit-1");

    assert_eq!(view(&page, cx), SshView::Editor);
    // Everything of the profile is there again, also what has no field:
    // its id and where its secrets are kept.
    assert_eq!(draft(&page, cx), lab());
    let texts = [
        (SshField::Name, "Lab"),
        (SshField::Host, "10.0.3.7"),
        (SshField::Port, "2222"),
        (SshField::User, "ops"),
        (SshField::KeyPath, "~/.ssh/lab"),
        (SshField::JumpHost, "bastion.example.org"),
        (SshField::JumpPort, "2200"),
        (SshField::JumpUser, "jump"),
        (SshField::JumpKeyPath, ""),
        (SshField::ShellSettings, "~/.bashrc"),
    ];
    for (which, text) in texts {
        assert_eq!(field(&page, cx, which), text, "{which:?}");
    }
    // What the profile has chosen is shown with its own fields.
    for there in [
        "ssh-field-key-path",
        "ssh-field-passphrase",
        "ssh-field-jump-host",
        "ssh-field-jump-password",
        "ssh-field-shell-settings",
    ] {
        assert!(shown(cx, there), "{there}");
    }
    assert!(!unsaved(&page, cx));
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn the_login_choice_shows_only_its_own_fields(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    click(cx, "ssh-new");

    // The agent has nothing to fill in, only a word of help.
    assert!(shown(cx, "ssh-auth-help"));
    for hidden in [
        "ssh-field-key-path",
        "ssh-choose-key",
        "ssh-field-passphrase",
        "ssh-field-password",
    ] {
        assert!(!shown(cx, hidden), "{hidden}");
    }

    click(cx, "ssh-auth-key");
    assert_eq!(draft(&page, cx).auth, SshAuth::Key);
    for there in [
        "ssh-field-key-path",
        "ssh-choose-key",
        "ssh-field-passphrase",
    ] {
        assert!(shown(cx, there), "{there}");
    }
    assert!(!shown(cx, "ssh-field-password") && !shown(cx, "ssh-auth-help"));
    // The three logins stand in one row, in the order of the arrow keys,
    // and the fields of the chosen one under them.
    let logins = ["agent", "key", "password"].map(|login| bounds(cx, &format!("ssh-auth-{login}")));
    assert!(left_of(logins[0], logins[1]) && left_of(logins[1], logins[2]));
    assert!(above(
        bounds(cx, "ssh-auth-password"),
        bounds(cx, "ssh-field-key-path")
    ));
    assert!(above(
        bounds(cx, "ssh-field-key-path"),
        bounds(cx, "ssh-field-passphrase")
    ));

    click(cx, "ssh-auth-password");
    assert_eq!(draft(&page, cx).auth, SshAuth::Password);
    assert!(shown(cx, "ssh-field-password"));
    for hidden in [
        "ssh-field-key-path",
        "ssh-choose-key",
        "ssh-field-passphrase",
        "ssh-auth-help",
    ] {
        assert!(!shown(cx, hidden), "{hidden}");
    }

    click(cx, "ssh-auth-agent");
    assert_eq!(draft(&page, cx).auth, SshAuth::Agent);
    assert!(shown(cx, "ssh-auth-help") && !shown(cx, "ssh-field-password"));
}

#[gpui::test]
fn the_arrow_keys_move_within_a_choice(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    click(cx, "ssh-new");
    // A click on an option gives the keyboard to the choice.
    click(cx, "ssh-auth-agent");

    cx.simulate_keystrokes("down");
    assert_eq!(draft(&page, cx).auth, SshAuth::Key);
    cx.simulate_keystrokes("right");
    assert_eq!(draft(&page, cx).auth, SshAuth::Password);
    cx.simulate_keystrokes("down right");
    assert_eq!(
        draft(&page, cx).auth,
        SshAuth::Password,
        "the end is an end"
    );
    cx.simulate_keystrokes("up");
    assert_eq!(draft(&page, cx).auth, SshAuth::Key);
    cx.simulate_keystrokes("left left up");
    assert_eq!(draft(&page, cx).auth, SshAuth::Agent);

    click(cx, "ssh-shell-host");
    cx.simulate_keystrokes("down");
    assert_eq!(draft(&page, cx).shell, SshShell::Clean);
    cx.simulate_keystrokes("down");
    assert_eq!(draft(&page, cx).shell, SshShell::Own);
    assert!(shown(cx, "ssh-field-shell-settings"));
    cx.simulate_keystrokes("up");
    assert!(!shown(cx, "ssh-field-shell-settings"));
}

#[gpui::test]
fn the_jump_switch_shows_and_hides_its_fields(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    click(cx, "ssh-new");
    let jump_fields = [
        "ssh-field-jump-host",
        "ssh-field-jump-port",
        "ssh-field-jump-user",
        "ssh-jump-auth-agent",
        "ssh-jump-auth-key",
        "ssh-jump-auth-password",
    ];
    for hidden in jump_fields {
        assert!(!shown(cx, hidden), "{hidden}");
    }
    assert!(draft(&page, cx).jumps.is_empty());

    click(cx, "ssh-switch-jump");

    for there in jump_fields {
        assert!(shown(cx, there), "{there}");
    }
    assert_eq!(draft(&page, cx).jumps, [SshJump::default()]);
    assert_eq!(field(&page, cx, SshField::JumpPort), "22");

    // The jump host has the same choice of a login, with fields of its own.
    click(cx, "ssh-jump-auth-key");
    assert!(shown(cx, "ssh-field-jump-key-path") && shown(cx, "ssh-jump-choose-key"));
    assert!(shown(cx, "ssh-field-jump-passphrase"));
    assert!(!shown(cx, "ssh-field-key-path"), "the target is as it was");
    type_into(cx, "jump-host", "bastion.example.org");
    let jump = draft(&page, cx).jumps.remove(0);
    assert_eq!(jump.host, "bastion.example.org");
    assert_eq!(jump.auth, SshAuth::Key);

    click(cx, "ssh-switch-jump");

    for hidden in jump_fields {
        assert!(!shown(cx, hidden), "{hidden}");
    }
    assert!(!shown(cx, "ssh-field-jump-key-path"));
    assert!(draft(&page, cx).jumps.is_empty());
}

#[gpui::test]
fn the_switches_of_a_session_are_what_the_profile_gets(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    click(cx, "ssh-new");

    click(cx, "ssh-switch-agents");
    click(cx, "ssh-switch-clipboard");
    let profile = draft(&page, cx);
    assert!(profile.agent_host && profile.clipboard_write && profile.tmux);

    click(cx, "ssh-switch-agents");
    assert!(!draft(&page, cx).agent_host);
}

#[gpui::test]
fn the_keyring_is_offered_as_the_place_of_the_secrets_only_where_the_run_reaches_one(
    cx: &mut TestAppContext,
) {
    let (page, cx, _events) = open(cx);
    click(cx, "ssh-new");
    // A login that keeps a secret: only then is where it is kept a question.
    click(cx, "ssh-auth-password");

    // Without a keyring there is no choice, and one line says why.
    assert!(!shown(cx, "ssh-switch-keyring"));
    assert!(shown(cx, "ssh-keyring-missing"));
    assert_eq!(draft(&page, cx).secret_source, None);

    // With one, the switch; off is the vault, which needs no name.
    page.update(cx, |page, cx| page.set_keyring(true, cx));
    assert!(shown(cx, "ssh-switch-keyring"));
    assert!(!shown(cx, "ssh-keyring-missing"));
    click(cx, "ssh-switch-keyring");
    assert_eq!(draft(&page, cx).secret_source.as_deref(), Some("keyring"));
    click(cx, "ssh-switch-keyring");
    assert_eq!(draft(&page, cx).secret_source, None);
}

#[gpui::test]
fn a_profile_that_names_a_keyring_this_run_does_not_reach_shows_it_and_can_go_back_to_the_vault(
    cx: &mut TestAppContext,
) {
    let (page, cx, _events) = open(cx);
    let in_keyring = SshProfile {
        secret_source: Some("keyring".into()),
        ..lab()
    };
    list(&page, cx, vec![in_keyring]);
    with_window(&page, cx, |page, window, cx| {
        page.edit_profile("p-lab", window, cx)
    });

    // What the profile names is shown as it is, never quietly the vault.
    assert!(shown(cx, "ssh-switch-keyring"));
    assert!(!shown(cx, "ssh-keyring-missing"));
    assert_eq!(draft(&page, cx).secret_source.as_deref(), Some("keyring"));
    // Back to the vault, and not again to a keyring that is not there.
    click(cx, "ssh-switch-keyring");
    assert_eq!(draft(&page, cx).secret_source, None);
    assert!(!shown(cx, "ssh-switch-keyring"));
    assert!(shown(cx, "ssh-keyring-missing"));
}

#[gpui::test]
fn space_and_enter_use_a_switch_with_the_keyboard(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    click(cx, "ssh-new");
    // The click switches it on and leaves the keyboard on it.
    click(cx, "ssh-switch-agents");
    assert!(draft(&page, cx).agent_host);

    cx.simulate_keystrokes("space");
    assert!(!draft(&page, cx).agent_host);
    cx.simulate_keystrokes("enter");
    assert!(draft(&page, cx).agent_host);
}

/// Nothing in Mimir remembers the arrangement on the host yet: the profile
/// keeps the wish, and the page offers no switch without an effect.
///
/// Fails if the switch comes back, or if saving a profile that has the wish
/// drops it (or keeps it without tmux, against the rule of the core).
#[gpui::test]
fn the_arrangement_on_the_host_is_kept_as_it_was_and_not_offered(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    list(&page, cx, vec![lab()]);
    with_window(&page, cx, |page, window, cx| {
        page.edit_profile("p-lab", window, cx)
    });
    assert!(!shown(cx, "ssh-switch-layout"));
    assert!(draft(&page, cx).layout_on_host, "as the profile had it");

    click(cx, "ssh-switch-tmux");
    let profile = draft(&page, cx);
    assert!(!profile.tmux && !profile.layout_on_host, "off with tmux");
    // From tmux two steps lead past the agents to the clipboard.
    let agents = profile.agent_host;
    cx.simulate_keystrokes("tab tab space");
    let profile = draft(&page, cx);
    assert!(!profile.clipboard_write, "it was on");
    assert_eq!(profile.agent_host, agents);
    click(cx, "ssh-switch-tmux");
    assert!(draft(&page, cx).tmux && !draft(&page, cx).layout_on_host);
}

#[gpui::test]
fn save_asks_for_the_profile_as_it_was_typed(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    click(cx, "ssh-new");
    // Blanks at the ends are the core's to trim, not the page's.
    type_into(cx, "name", " Build server ");
    type_into(cx, "host", " build.example.org");
    type_into(cx, "port", "2200");
    type_into(cx, "user", "deploy ");
    click(cx, "ssh-switch-agents");

    click(cx, "ssh-save");

    let expected = SshProfile {
        name: " Build server ".into(),
        host: " build.example.org".into(),
        port: 2200,
        user: "deploy ".into(),
        agent_host: true,
        ..SshProfile::default()
    };
    assert_eq!(
        *events.borrow(),
        [SshPageEvent::SaveRequested(SaveRequest {
            profile: expected,
            // Nothing was typed: what is kept stays as it is.
            secret: None,
            jump_secrets: Vec::new(),
        })]
    );
    assert_eq!(
        view(&page, cx),
        SshView::Editor,
        "the editor stays until the owner answers"
    );
}

#[gpui::test]
fn a_changed_profile_is_saved_under_its_id(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);
    click(cx, "ssh-edit-1");

    type_into(cx, "name", "Lab 2");
    click(cx, "ssh-save");

    let expected = SshProfile {
        name: "Lab 2".into(),
        ..lab()
    };
    let requests = saved(&events);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].profile, expected);
    assert_eq!(requests[0].profile.id, "p-lab");
    assert_eq!(requests[0].secret, None);
    assert!(requests[0].jump_secrets.is_empty());
}

#[gpui::test]
fn a_typed_password_travels_with_the_save(cx: &mut TestAppContext) {
    let (_page, cx, events) = open(cx);
    click(cx, "ssh-new");
    type_into(cx, "host", "old.example.org");
    click(cx, "ssh-auth-password");
    type_into(cx, "password", PASSWORD);

    click(cx, "ssh-save");

    let requests = saved(&events);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].profile.auth, SshAuth::Password);
    assert_eq!(typed_secret(&requests[0].secret), Some(PASSWORD));
    assert!(requests[0].jump_secrets.is_empty());
}

#[gpui::test]
fn the_passphrase_of_a_key_and_the_secret_of_the_jump_host_travel_too(cx: &mut TestAppContext) {
    let (_page, cx, events) = open(cx);
    click(cx, "ssh-new");
    click(cx, "ssh-auth-key");
    type_into(cx, "key-path", "~/.ssh/id_ed25519");
    type_into(cx, "passphrase", PASSPHRASE);
    click(cx, "ssh-switch-jump");
    click(cx, "ssh-jump-auth-password");
    type_into(cx, "jump-password", JUMP_PASSWORD);

    click(cx, "ssh-save");

    let requests = saved(&events);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].profile.key_path, "~/.ssh/id_ed25519");
    assert_eq!(typed_secret(&requests[0].secret), Some(PASSPHRASE));
    let [(SecretSlot::Jump, typed)] = &requests[0].jump_secrets[..] else {
        panic!("one secret of the first jump host: {requests:?}");
    };
    assert_eq!(typed.expose(), JUMP_PASSWORD);
}

#[gpui::test]
fn a_secret_typed_for_a_login_that_is_not_chosen_stays_behind(cx: &mut TestAppContext) {
    let (_page, cx, events) = open(cx);
    click(cx, "ssh-new");
    click(cx, "ssh-auth-password");
    type_into(cx, "password", PASSWORD);
    // The user thinks again: the agent it is.
    click(cx, "ssh-auth-agent");

    click(cx, "ssh-save");

    let requests = saved(&events);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].profile.auth, SshAuth::Agent);
    assert_eq!(requests[0].secret, None);
}

#[gpui::test]
fn save_is_not_sent_twice_while_the_owner_has_not_answered(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    click(cx, "ssh-new");
    type_into(cx, "host", "build.example.org");

    click(cx, "ssh-save");
    assert!(shown(cx, "ssh-saving") && !shown(cx, "ssh-save"));
    click(cx, "ssh-saving");
    cx.simulate_keystrokes("enter space");

    assert_eq!(saved(&events).len(), 1);

    // Once the owner has answered, Save is there again.
    page.update(cx, |page, cx| page.save_refused(Vec::new(), cx));
    assert!(shown(cx, "ssh-save") && !shown(cx, "ssh-saving"));
    click(cx, "ssh-save");
    assert_eq!(saved(&events).len(), 2);
}

#[gpui::test]
fn a_kept_password_is_offered_to_be_forgotten_and_that_needs_a_second_click(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx);
    let kept = vec![KeptSecret {
        id: "p-pw".into(),
        slot: SecretSlot::Login,
    }];
    page.update(cx, |page, cx| {
        page.set_profiles(vec![build_server(), with_password()], kept, cx)
    });

    // A profile without a kept secret offers nothing to forget.
    click(cx, "ssh-edit-0");
    click(cx, "ssh-auth-password");
    assert!(shown(cx, "ssh-field-password") && !shown(cx, "ssh-forget"));
    click(cx, "ssh-cancel");
    click(cx, "ssh-discard");

    click(cx, "ssh-edit-1");
    assert_eq!(field(&page, cx, SshField::Host), "old.example.org");
    // The field is empty: what is kept is not shown, not even as bullets.
    assert!(shown(cx, "ssh-field-password"));
    assert!(above(
        bounds(cx, "ssh-field-password"),
        bounds(cx, "ssh-forget")
    ));
    assert!(!unsaved(&page, cx));

    click(cx, "ssh-forget");
    assert_eq!(*events.borrow(), [], "the first click only asks");
    assert!(shown(cx, "ssh-forget-yes") && shown(cx, "ssh-forget-no"));
    assert!(!shown(cx, "ssh-forget"));

    click(cx, "ssh-forget-yes");
    assert_eq!(
        *events.borrow(),
        [SshPageEvent::ForgetSecretRequested {
            id: "p-pw".into(),
            slot: SecretSlot::Login
        }]
    );
    assert_eq!(view(&page, cx), SshView::Editor);

    // The owner says that nothing is kept any more: nothing to forget.
    page.update(cx, |page, cx| {
        page.set_profiles(vec![build_server(), with_password()], Vec::new(), cx)
    });
    assert!(!shown(cx, "ssh-forget") && !shown(cx, "ssh-forget-yes"));
}

/// Decision of the owner of 24 December 2026: a changed host or user of the
/// target forgets the stored secret, and the form says so before saving.
///
/// Fails where the form says nothing while the fields name another host,
/// user or port than the profile had (`forgets_on_save`), or says it where
/// nothing is kept or nothing changed.
#[gpui::test]
fn the_form_says_before_saving_that_another_host_or_user_forgets_what_is_kept(
    cx: &mut TestAppContext,
) {
    let (page, cx, _events) = open(cx);
    let kept = vec![KeptSecret {
        id: "p-pw".into(),
        slot: SecretSlot::Login,
    }];
    page.update(cx, |page, cx| {
        page.set_profiles(vec![build_server(), with_password()], kept, cx)
    });
    click(cx, "ssh-edit-1");
    assert!(shown(cx, "ssh-forget"));
    assert!(!shown(cx, "ssh-forgets-on-save"), "nothing changed yet");

    for (field, other, as_it_was) in [
        ("host", "new.example.org", "old.example.org"),
        ("user", "root", "admin"),
        ("port", "2222", "22"),
    ] {
        type_into(cx, field, other);
        cx.run_until_parked();
        assert!(shown(cx, "ssh-forgets-on-save"), "{field}");
        type_into(cx, field, as_it_was);
        cx.run_until_parked();
        assert!(!shown(cx, "ssh-forgets-on-save"), "{field} as it was");
    }
    // What does not say where the login goes forgets nothing.
    type_into(cx, "name", "Another name");
    cx.run_until_parked();
    assert!(!shown(cx, "ssh-forgets-on-save"));
    // Both languages say it.
    for locale in ["en", "de"] {
        let said = mimir_ui::text("ssh.forgotten_on_save", locale);
        assert!(!said.contains("ssh."), "{locale}");
    }

    // Nothing kept: nothing to say, whatever is typed.
    click(cx, "ssh-cancel");
    click(cx, "ssh-discard");
    click(cx, "ssh-edit-0");
    type_into(cx, "host", "elsewhere.example.org");
    cx.run_until_parked();
    assert!(!shown(cx, "ssh-forgets-on-save"));
}

/// Decision of the owner of 24 December 2026: a profile of another instance
/// that cannot be copied as it is opens in the form, whole, with what is
/// wrong with it, and the user saves it as a new profile.
///
/// Fails where `adjust_copy` drops a jump host, opens the copy under an id,
/// or shows the form without the problems.
#[gpui::test]
fn a_copy_that_could_not_be_taken_over_opens_in_the_form_with_its_problems(
    cx: &mut TestAppContext,
) {
    use mimir_proto::ssh::{SshFieldProblem, SshJump, SshProblem};
    let (page, cx, _events) = open(cx);
    let hop = |host: &str, slot| SshJump {
        host: host.to_owned(),
        slot,
        ..SshJump::default()
    };
    let copy = SshProfile {
        id: "an-id-of-the-other-instance".into(),
        name: "Odd one".into(),
        host: "not a host".into(),
        user: "dev".into(),
        jumps: vec![hop("one.example.org", 1), hop("two.example.org", 2)],
        ..SshProfile::default()
    };
    let problems = vec![SshFieldProblem {
        field: SshField::Host,
        problem: SshProblem::Invalid,
    }];
    with_window(&page, cx, |page, window, cx| {
        page.adjust_copy(copy.clone(), problems.clone(), window, cx)
    });
    cx.run_until_parked();

    assert_eq!(view(&page, cx), SshView::Editor);
    assert_eq!(field(&page, cx, SshField::Host), "not a host");
    assert_eq!(page.read_with(cx, |page, _| page.problems()), problems);
    let draft = page
        .read_with(cx, |page, cx| page.draft(cx))
        .expect("a draft");
    assert_eq!(draft.id, "", "a new profile of this instance");
    let hosts: Vec<&str> = draft.jumps.iter().map(|jump| jump.host.as_str()).collect();
    assert_eq!(hosts, ["one.example.org", "two.example.org"]);
}

#[gpui::test]
fn keeping_the_secret_takes_the_question_back(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    let kept = vec![KeptSecret {
        id: "p-pw".into(),
        slot: SecretSlot::Login,
    }];
    page.update(cx, |page, cx| {
        page.set_profiles(vec![with_password()], kept, cx)
    });
    click(cx, "ssh-edit-0");

    click(cx, "ssh-forget");
    click(cx, "ssh-forget-no");
    assert!(shown(cx, "ssh-forget") && !shown(cx, "ssh-forget-yes"));

    // Escape takes it back as well, and leaves the editor open.
    click(cx, "ssh-forget");
    cx.simulate_keystrokes("escape");
    assert!(shown(cx, "ssh-forget") && !shown(cx, "ssh-forget-yes"));
    assert_eq!(view(&page, cx), SshView::Editor);

    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn a_kept_password_is_no_passphrase_for_another_login(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    let kept = vec![KeptSecret {
        id: "p-pw".into(),
        slot: SecretSlot::Login,
    }];
    page.update(cx, |page, cx| {
        page.set_profiles(vec![with_password()], kept, cx)
    });
    click(cx, "ssh-edit-0");
    assert!(shown(cx, "ssh-forget"));

    click(cx, "ssh-auth-key");
    assert!(shown(cx, "ssh-field-passphrase"));
    assert!(
        !shown(cx, "ssh-forget"),
        "what is kept is not for this login"
    );

    click(cx, "ssh-auth-password");
    assert!(shown(cx, "ssh-forget"));
}

#[gpui::test]
fn the_kept_secret_of_a_jump_host_is_forgotten_on_its_own(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    let kept = vec![KeptSecret {
        id: "p-lab".into(),
        slot: SecretSlot::Jump,
    }];
    page.update(cx, |page, cx| page.set_profiles(vec![lab()], kept, cx));
    click(cx, "ssh-edit-0");

    // Nothing is kept for the key of the target.
    assert!(!shown(cx, "ssh-forget"));
    click(cx, "ssh-jump-forget");
    click(cx, "ssh-jump-forget-yes");

    assert_eq!(
        *events.borrow(),
        [SshPageEvent::ForgetSecretRequested {
            id: "p-lab".into(),
            slot: SecretSlot::Jump
        }]
    );
}

#[gpui::test]
fn a_refused_save_shows_the_problem_under_its_field_and_keeps_what_was_typed(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx);
    click(cx, "ssh-new");
    type_into(cx, "name", "Somewhere");
    click(cx, "ssh-save");
    assert_eq!(saved(&events).len(), 1);
    let too_long = SshFieldProblem {
        field: SshField::User,
        problem: SshProblem::TooLong { max: 32 },
    };

    page.update(cx, |page, cx| {
        page.save_refused(vec![missing(SshField::Host), too_long], cx)
    });

    assert_eq!(view(&page, cx), SshView::Editor);
    assert_eq!(field(&page, cx, SshField::Name), "Somewhere");
    assert_eq!(problems(&page, cx), [missing(SshField::Host), too_long]);
    // Each problem stands right under its field, before the next one.
    let problem = bounds(cx, "ssh-problem-host");
    assert!(above(bounds(cx, "ssh-field-host"), problem));
    assert!(above(problem, bounds(cx, "ssh-field-port")));
    let problem = bounds(cx, "ssh-problem-user");
    assert!(above(bounds(cx, "ssh-field-user"), problem));
    assert!(above(problem, bounds(cx, "ssh-auth-agent")));
    assert!(!shown(cx, "ssh-problem-name") && !shown(cx, "ssh-problem-port"));
    // The fields say it all: no second word beside Save.
    assert!(!shown(cx, "ssh-not-saved"));

    // The keyboard is in the first field with a problem.
    cx.simulate_input("h");
    assert_eq!(field(&page, cx, SshField::Host), "h");
    assert_eq!(field(&page, cx, SshField::Name), "Somewhere");
}

#[gpui::test]
fn editing_a_field_removes_its_problem_and_no_other(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    click(cx, "ssh-new");
    click(cx, "ssh-save");
    page.update(cx, |page, cx| {
        page.save_refused(vec![missing(SshField::Host), missing(SshField::User)], cx)
    });
    assert!(shown(cx, "ssh-problem-host") && shown(cx, "ssh-problem-user"));

    type_into(cx, "host", "build.example.org");

    assert_eq!(problems(&page, cx), [missing(SshField::User)]);
    assert!(!shown(cx, "ssh-problem-host"));
    assert!(shown(cx, "ssh-problem-user"));

    type_into(cx, "user", "deploy");
    assert_eq!(problems(&page, cx), []);
    assert!(!shown(cx, "ssh-problem-user"));
}

#[gpui::test]
fn a_refusal_that_no_field_shows_is_said_beside_save(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    click(cx, "ssh-new");
    click(cx, "ssh-save");

    // The login is the agent, so the field of the key is not on the page.
    page.update(cx, |page, cx| {
        page.save_refused(vec![missing(SshField::KeyPath)], cx)
    });
    assert!(!shown(cx, "ssh-problem-key-path"));
    // Save is in the band; what it could not do is said right under the
    // band, across the page and above everything that scrolls.
    let note = bounds(cx, "ssh-not-saved");
    let band = bounds(cx, "ssh-band");
    assert!(inside(bounds(cx, "ssh-save"), band));
    assert_eq!(note.top(), band.bottom());
    // The bar with the section is part of what does not scroll.
    let bar = bounds(cx, "ssh-section-bar");
    assert_eq!(bar.top(), note.bottom());
    assert_eq!(bounds(cx, "ssh-main").top(), bar.bottom());
    assert!(above(note, bounds(cx, "ssh-field-name")));

    // A refusal without a reason is said as well.
    click(cx, "ssh-save");
    page.update(cx, |page, cx| page.save_refused(Vec::new(), cx));
    assert!(shown(cx, "ssh-not-saved"));

    // It goes when the user changes something.
    type_into(cx, "host", "build.example.org");
    assert!(!shown(cx, "ssh-not-saved"));
}

#[gpui::test]
fn a_port_that_is_no_number_is_refused_without_asking_the_owner(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    click(cx, "ssh-new");
    type_into(cx, "host", "build.example.org");

    type_into(cx, "port", "");
    click(cx, "ssh-save");
    assert_eq!(*events.borrow(), []);
    assert_eq!(problems(&page, cx), [missing(SshField::Port)]);
    let problem = bounds(cx, "ssh-problem-port");
    assert!(above(bounds(cx, "ssh-field-port"), problem));
    assert!(above(problem, bounds(cx, "ssh-field-user")));
    assert_eq!(view(&page, cx), SshView::Editor);
    // The keyboard is in the field: what is typed now is the port.
    cx.simulate_input("0");
    assert_eq!(field(&page, cx, SshField::Port), "0");
    assert_eq!(problems(&page, cx), [], "editing removes the problem");

    for wrong in ["0", "70000", "65536"] {
        type_into(cx, "port", wrong);
        click(cx, "ssh-save");
        assert_eq!(*events.borrow(), [], "{wrong}");
        assert_eq!(problems(&page, cx), [invalid(SshField::Port)], "{wrong}");
    }

    type_into(cx, "port", "443");
    click(cx, "ssh-save");
    let requests = saved(&events);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].profile.port, 443);
    assert_eq!(problems(&page, cx), []);
}

#[gpui::test]
fn the_port_of_a_jump_host_is_checked_only_while_there_is_one(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    click(cx, "ssh-new");
    click(cx, "ssh-switch-jump");
    type_into(cx, "jump-port", "");

    click(cx, "ssh-save");
    assert_eq!(*events.borrow(), []);
    assert_eq!(problems(&page, cx), [missing(SshField::JumpPort)]);
    assert!(shown(cx, "ssh-problem-jump-port"));

    click(cx, "ssh-switch-jump");
    click(cx, "ssh-save");
    assert_eq!(saved(&events).len(), 1);
}

#[gpui::test]
fn a_port_field_takes_digits_only(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    click(cx, "ssh-new");

    type_into(cx, "port", "2a2 b0x0");
    assert_eq!(field(&page, cx, SshField::Port), "2200");

    // And no more of them than a port has.
    type_into(cx, "port", "1234567");
    assert_eq!(field(&page, cx, SshField::Port), "12345");
}

#[gpui::test]
fn a_saved_profile_leads_back_to_the_list(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);
    click(cx, "ssh-edit-1");
    type_into(cx, "name", "Lab 2");
    click(cx, "ssh-save");
    assert_eq!(view(&page, cx), SshView::Editor);

    page.update(cx, |page, cx| page.save_done(cx));

    assert_eq!(view(&page, cx), SshView::List);
    assert!(!unsaved(&page, cx));
    assert!(shown(cx, "ssh-row-0") && shown(cx, "ssh-row-1"));
    assert!(!shown(cx, "ssh-field-name") && !shown(cx, "ssh-save"));
    // The keyboard is on the row of the profile that was saved.
    cx.simulate_keystrokes("enter");
    assert_eq!(
        events.borrow().last(),
        Some(&SshPageEvent::ConnectRequested { id: "p-lab".into() })
    );
}

#[gpui::test]
fn a_new_profile_has_the_keyboard_on_its_row_once_it_is_saved(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server()]);
    click(cx, "ssh-new");
    type_into(cx, "host", "raspberrypi");
    type_into(cx, "user", "pi");
    click(cx, "ssh-save");

    // The owner answers, and the list with the new profile follows.
    page.update(cx, |page, cx| page.save_done(cx));
    list(&page, cx, vec![build_server(), pi()]);

    assert_eq!(view(&page, cx), SshView::List);
    cx.simulate_keystrokes("enter");
    assert_eq!(
        events.borrow().last(),
        Some(&SshPageEvent::ConnectRequested { id: "p-pi".into() })
    );
}

#[gpui::test]
fn the_secrets_that_were_typed_do_not_stay_in_their_fields(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![with_password()]);
    click(cx, "ssh-edit-0");
    type_into(cx, "password", PASSWORD);
    click(cx, "ssh-save");
    page.update(cx, |page, cx| page.save_done(cx));

    // The same profile again: nothing is left of what was typed.
    click(cx, "ssh-edit-0");
    assert!(!unsaved(&page, cx));
    click(cx, "ssh-save");

    let requests = saved(&events);
    assert_eq!(requests.len(), 2);
    assert_eq!(typed_secret(&requests[0].secret), Some(PASSWORD));
    assert_eq!(requests[1].secret, None);
}

#[gpui::test]
fn cancel_leaves_at_once_without_changes_and_asks_first_with_them(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server()]);

    click(cx, "ssh-new");
    click(cx, "ssh-cancel");
    assert_eq!(view(&page, cx), SshView::List);

    click(cx, "ssh-edit-0");
    type_into(cx, "name", "CI");
    click(cx, "ssh-cancel");
    assert_eq!(view(&page, cx), SshView::Editor, "it asks first");
    // The question stands where Save and Cancel were: in the band.
    assert!(shown(cx, "ssh-discard") && shown(cx, "ssh-keep-editing"));
    assert!(!shown(cx, "ssh-save") && !shown(cx, "ssh-cancel"));
    let band = bounds(cx, "ssh-band");
    for answer in ["ssh-discard", "ssh-keep-editing"] {
        let answer = bounds(cx, answer);
        assert!(inside(answer, band), "{answer:?} in {band:?}");
    }
    assert!(left_of(
        bounds(cx, "ssh-keep-editing"),
        bounds(cx, "ssh-back")
    ));

    click(cx, "ssh-keep-editing");
    assert_eq!(view(&page, cx), SshView::Editor);
    assert_eq!(field(&page, cx, SshField::Name), "CI");
    assert!(shown(cx, "ssh-save") && shown(cx, "ssh-cancel"));
    assert!(!shown(cx, "ssh-discard"));

    click(cx, "ssh-cancel");
    click(cx, "ssh-discard");
    assert_eq!(view(&page, cx), SshView::List);
    assert!(!unsaved(&page, cx));

    // The profile is as it was, and nobody was asked for anything.
    click(cx, "ssh-edit-0");
    assert_eq!(draft(&page, cx), build_server());
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn escape_in_the_editor_does_what_cancel_does(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server()]);

    // Without changes: back to the list, and the page is not left.
    click(cx, "ssh-new");
    cx.simulate_keystrokes("escape");
    assert_eq!(view(&page, cx), SshView::List);
    assert_eq!(*events.borrow(), []);

    // With changes it asks, and a second Escape takes the question back.
    click(cx, "ssh-new");
    cx.simulate_input("x");
    assert_eq!(field(&page, cx, SshField::Name), "x");
    cx.simulate_keystrokes("escape");
    assert_eq!(view(&page, cx), SshView::Editor);
    assert!(shown(cx, "ssh-discard"));
    cx.simulate_keystrokes("escape");
    assert!(!shown(cx, "ssh-discard"));
    assert_eq!(view(&page, cx), SshView::Editor);
    // The keyboard is back in the field it came from.
    cx.simulate_input("y");
    assert_eq!(field(&page, cx, SshField::Name), "xy");

    // From a switch it is the same.
    click(cx, "ssh-switch-agents");
    cx.simulate_keystrokes("escape");
    assert!(shown(cx, "ssh-discard"));
    click(cx, "ssh-discard");
    assert_eq!(view(&page, cx), SshView::List);

    // In the list Escape leaves the page.
    cx.simulate_keystrokes("escape");
    assert_eq!(*events.borrow(), [SshPageEvent::Closed]);
}

#[gpui::test]
fn the_page_knows_whether_the_editor_holds_changes_that_were_not_saved(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    list(&page, cx, vec![with_password()]);
    assert!(!unsaved(&page, cx), "the list has nothing to save");

    click(cx, "ssh-edit-0");
    assert!(!unsaved(&page, cx), "opening changes nothing");

    type_into(cx, "name", "New box");
    assert!(unsaved(&page, cx));
    type_into(cx, "name", "Old box");
    assert!(!unsaved(&page, cx), "typed back, it is as it was");

    click(cx, "ssh-switch-clipboard");
    assert!(unsaved(&page, cx));
    click(cx, "ssh-switch-clipboard");
    assert!(!unsaved(&page, cx));

    click(cx, "ssh-shell-clean");
    assert!(unsaved(&page, cx));
    click(cx, "ssh-shell-host");
    assert!(!unsaved(&page, cx));

    // A port that is no number is a change as well.
    type_into(cx, "port", "");
    assert!(unsaved(&page, cx));
    type_into(cx, "port", "22");
    assert!(!unsaved(&page, cx));

    // A typed secret is one: it would be lost.
    type_into(cx, "password", PASSWORD);
    assert!(unsaved(&page, cx));
    type_into(cx, "password", "");
    assert!(!unsaved(&page, cx));
}

#[gpui::test]
fn choose_asks_for_the_keys_and_a_click_on_one_takes_its_path(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    click(cx, "ssh-new");
    click(cx, "ssh-auth-key");

    click(cx, "ssh-choose-key");

    assert_eq!(*events.borrow(), [SshPageEvent::KeysRequested]);
    // Nothing is listed before the owner has answered.
    assert!(!shown(cx, "ssh-key-0") && !shown(cx, "ssh-no-keys"));

    let keys = vec![
        SshKey {
            path: "/home/user/.ssh/id_ed25519".into(),
            kind: "ed25519".into(),
        },
        SshKey {
            path: "/home/user/.ssh/work_rsa".into(),
            kind: "rsa".into(),
        },
    ];
    page.update(cx, |page, cx| page.set_keys(keys, cx));

    // The keys stand under the field they are for, in the order given.
    let first = bounds(cx, "ssh-key-0");
    let second = bounds(cx, "ssh-key-1");
    assert!(above(bounds(cx, "ssh-field-key-path"), first));
    assert!(above(first, second));
    assert!(above(second, bounds(cx, "ssh-field-passphrase")));
    assert!(!shown(cx, "ssh-key-2") && !shown(cx, "ssh-no-keys"));

    click(cx, "ssh-key-1");

    assert_eq!(
        field(&page, cx, SshField::KeyPath),
        "/home/user/.ssh/work_rsa"
    );
    assert_eq!(draft(&page, cx).key_path, "/home/user/.ssh/work_rsa");
    assert!(!shown(cx, "ssh-key-0"), "the list has done its work");
    assert_eq!(*events.borrow(), [SshPageEvent::KeysRequested]);
    // The keyboard is in the field: the path can be changed by hand.
    cx.simulate_input("2");
    assert_eq!(
        field(&page, cx, SshField::KeyPath),
        "/home/user/.ssh/work_rsa2"
    );
}

#[gpui::test]
fn an_empty_answer_says_that_no_keys_were_found(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    click(cx, "ssh-new");
    click(cx, "ssh-auth-key");
    click(cx, "ssh-choose-key");

    page.update(cx, |page, cx| page.set_keys(Vec::new(), cx));

    let note = bounds(cx, "ssh-no-keys");
    assert!(above(bounds(cx, "ssh-field-key-path"), note));
    assert!(!shown(cx, "ssh-key-0"));

    // Escape closes it, and the path can be typed.
    cx.simulate_keystrokes("escape");
    assert!(!shown(cx, "ssh-no-keys"));
    assert_eq!(view(&page, cx), SshView::Editor);
    assert!(!shown(cx, "ssh-discard"), "Escape closed the list, no more");
    cx.simulate_input("~/.ssh/mine");
    assert_eq!(field(&page, cx, SshField::KeyPath), "~/.ssh/mine");
    assert_eq!(*events.borrow(), [SshPageEvent::KeysRequested]);
}

#[gpui::test]
fn the_key_of_a_jump_host_can_be_chosen_as_well(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    click(cx, "ssh-new");
    click(cx, "ssh-switch-jump");
    click(cx, "ssh-jump-auth-key");

    click(cx, "ssh-jump-choose-key");
    assert_eq!(*events.borrow(), [SshPageEvent::KeysRequested]);
    let keys = vec![SshKey {
        path: "/home/user/.ssh/bastion".into(),
        kind: "ed25519-sk".into(),
    }];
    page.update(cx, |page, cx| page.set_keys(keys, cx));
    assert!(!shown(cx, "ssh-key-0"), "the list is under the other field");
    click(cx, "ssh-jump-key-0");

    assert_eq!(
        field(&page, cx, SshField::JumpKeyPath),
        "/home/user/.ssh/bastion"
    );
    assert_eq!(field(&page, cx, SshField::KeyPath), "");
}

// The keyboard alone.

#[gpui::test]
fn tab_moves_through_the_fields_in_the_order_of_the_page(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    // The editor opens with the keyboard in its first field.
    click(cx, "ssh-new");

    cx.simulate_input("a");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("b");
    // What a field holds is selected when Tab comes to it.
    cx.simulate_keystrokes("tab");
    cx.simulate_input("2200");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("u");
    // The way of the login ("Anmeldung") is one stop, the choice of a
    // login the next; an arrow key chooses.
    cx.simulate_keystrokes("tab tab down tab");
    cx.simulate_input("k");
    // Behind the path is the action that lists the keys, then the
    // passphrase.
    cx.simulate_keystrokes("tab tab");
    cx.simulate_input(PASSPHRASE);

    let typed = SshProfile {
        name: "a".into(),
        host: "b".into(),
        port: 2200,
        user: "u".into(),
        auth: SshAuth::Key,
        key_path: "k".into(),
        ..SshProfile::default()
    };
    assert_eq!(draft(&page, cx), typed);

    // And back again with Shift.
    cx.simulate_keystrokes("shift-tab shift-tab");
    cx.simulate_input("z");
    assert_eq!(draft(&page, cx).key_path, "z");
    cx.simulate_keystrokes("shift-tab shift-tab shift-tab shift-tab shift-tab");
    cx.simulate_input("host");
    assert_eq!(draft(&page, cx).host, "host");

    // Enter in a field saves.
    cx.simulate_keystrokes("enter");
    let requests = saved(&events);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].profile.host, "host");
    assert_eq!(typed_secret(&requests[0].secret), Some(PASSPHRASE));
}

#[gpui::test]
fn tab_reaches_every_switch_and_action_and_goes_round(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    click(cx, "ssh-new");

    // From the name: host, port, user, the way of the login, the login,
    // then the switches.
    cx.simulate_keystrokes("tab tab tab tab tab tab space");
    assert_eq!(draft(&page, cx).jumps, [SshJump::default()]);
    cx.simulate_keystrokes("space tab space");
    assert!(draft(&page, cx).jumps.is_empty());
    assert!(!draft(&page, cx).tmux);
    cx.simulate_keystrokes("space tab space tab space");
    let profile = draft(&page, cx);
    assert!(profile.tmux && profile.agent_host);
    assert!(profile.clipboard_write);
    // Then the switch for the set of approvals that comes with Mimir, on
    // and off again.
    cx.simulate_keystrokes("tab space");
    assert_eq!(draft(&page, cx).approval_sets.len(), 1);
    cx.simulate_keystrokes("space");
    assert!(draft(&page, cx).approval_sets.is_empty());
    // Then the switch for the hooks of the host, in a group of its own. A
    // new profile has no action to set them up yet: it is not saved.
    cx.simulate_keystrokes("tab space");
    assert!(draft(&page, cx).hooks);
    // With them on, the switch "Hooks prüfen auch" follows (since the
    // checking hook); on and off again.
    cx.simulate_keystrokes("tab space");
    assert!(draft(&page, cx).hooks_check);
    cx.simulate_keystrokes("space");
    assert!(!draft(&page, cx).hooks_check);
    // Then the two switches of the record (since the record of the
    // agents): what was done, and prompts with it; they have a test of
    // their own.
    cx.simulate_keystrokes("tab tab");

    // Then the shell. From this last stop of the main part Tab goes round
    // to the band, which is read first: Save, Cancel, the way back, and on
    // into the form: the choice of what the profile is for (its first
    // question since the kinds), then the fields.
    cx.simulate_keystrokes("tab down tab tab tab tab tab");
    cx.simulate_input("n");
    let profile = draft(&page, cx);
    assert_eq!(profile.shell, SshShell::Clean);
    assert_eq!(profile.name, "n");
    assert_eq!(view(&page, cx), SshView::Editor);
    assert_eq!(*events.borrow(), []);

    // Save is one step before Cancel (back from the name over the choice
    // of the kind and the way back).
    cx.simulate_keystrokes("shift-tab shift-tab shift-tab shift-tab enter");
    assert_eq!(saved(&events).len(), 1);
}

#[gpui::test]
fn the_list_can_be_used_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);
    cx.focus(&page);

    // From the first row: its Edit, its Delete, the next row, its Edit.
    cx.simulate_keystrokes("tab tab tab tab enter");
    assert_eq!(view(&page, cx), SshView::Editor);
    assert_eq!(draft(&page, cx), lab());
    cx.simulate_keystrokes("escape");
    assert_eq!(view(&page, cx), SshView::List);

    // Back in the list the keyboard is on the row that was edited. Below
    // the last row there is nothing: an end is an end.
    cx.simulate_keystrokes("down down enter");
    assert_eq!(
        *events.borrow(),
        [SshPageEvent::ConnectRequested { id: "p-lab".into() }]
    );
    assert_eq!(view(&page, cx), SshView::List);

    // Above the first row is the action for a new profile, in the band;
    // from there the way down leads back to the first row.
    cx.simulate_keystrokes("up up down enter");
    assert_eq!(
        events.borrow()[1..],
        [SshPageEvent::ConnectRequested {
            id: "p-build".into()
        }]
    );
    cx.simulate_keystrokes("up enter");
    assert_eq!(view(&page, cx), SshView::Editor);
    assert_eq!(draft(&page, cx), SshProfile::default());
    assert_eq!(events.borrow().len(), 2);
}

#[gpui::test]
fn tab_walks_the_list_in_the_order_in_which_it_is_read(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);
    cx.focus(&page);

    // From the first row back: the way back, then the action for a new
    // profile, which the band has before it.
    cx.simulate_keystrokes("shift-tab shift-tab enter");
    assert_eq!(view(&page, cx), SshView::Editor);
    assert_eq!(draft(&page, cx), SshProfile::default());
    cx.simulate_keystrokes("escape");
    assert_eq!(view(&page, cx), SshView::List);

    // The keyboard is on the action again. Forward: the way back, the
    // first row, its Edit, its Delete, the second row.
    cx.simulate_keystrokes("tab tab tab tab tab enter");
    assert_eq!(
        *events.borrow(),
        [SshPageEvent::ConnectRequested { id: "p-lab".into() }]
    );
    // Then Edit, Delete, and under the rows the action that takes over the
    // profiles of the old Mimir.
    events.borrow_mut().clear();
    cx.simulate_keystrokes("tab tab tab enter");
    assert_eq!(*events.borrow(), [SshPageEvent::ImportRequested]);
    assert_eq!(view(&page, cx), SshView::List);
    // Last, the way to the page "Known hosts" (owner's decision D12).
    events.borrow_mut().clear();
    cx.simulate_keystrokes("tab enter");
    assert_eq!(*events.borrow(), [SshPageEvent::KnownHostsRequested]);
    assert_eq!(view(&page, cx), SshView::List);
    // And round the end to the band: New profile.
    cx.simulate_keystrokes("tab enter");
    assert_eq!(view(&page, cx), SshView::Editor);
    assert_eq!(draft(&page, cx), SshProfile::default());
}

#[gpui::test]
fn every_action_is_found_by_its_name(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    let kept = vec![KeptSecret {
        id: "p-pw".into(),
        slot: SecretSlot::Login,
    }];
    page.update(cx, |page, cx| {
        page.set_profiles(vec![build_server(), with_password()], kept, cx)
    });

    // The list: the band, the import under the rows, and the three actions
    // of every row.
    for action in ["ssh-new", "ssh-back", "ssh-import", "ssh-known-hosts"] {
        assert!(shown(cx, action), "{action}");
    }
    for row in 0..2 {
        for action in ["connect", "edit", "delete"] {
            assert!(shown(cx, &format!("ssh-{action}-{row}")), "{action} {row}");
        }
    }
    click(cx, "ssh-delete-0");
    assert!(shown(cx, "ssh-delete-yes-0") && shown(cx, "ssh-delete-no-0"));
    click(cx, "ssh-delete-no-0");

    // The editor: the band, the choices, the switches, and what a login
    // has to offer.
    click(cx, "ssh-edit-1");
    for action in [
        "ssh-save",
        "ssh-cancel",
        "ssh-back",
        "ssh-auth-agent",
        "ssh-auth-key",
        "ssh-auth-password",
        "ssh-forget",
        "ssh-switch-jump",
        "ssh-switch-tmux",
        "ssh-switch-agents",
        "ssh-switch-clipboard",
        "ssh-shell-host",
        "ssh-shell-clean",
        "ssh-shell-own",
    ] {
        assert!(shown(cx, action), "{action}");
    }
    click(cx, "ssh-auth-key");
    assert!(shown(cx, "ssh-choose-key"));
    click(cx, "ssh-cancel");
    assert!(shown(cx, "ssh-discard") && shown(cx, "ssh-keep-editing"));
    assert!(
        shown(cx, "ssh-back"),
        "the way back stays beside the question"
    );
}

#[gpui::test]
fn the_stop_with_the_keyboard_is_scrolled_into_view(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    click(cx, "ssh-new");
    cx.simulate_input("typed before");
    resize(cx, (900., 320.));
    // The main part is what scrolls; the band above it does not.
    let room = bounds(cx, "ssh-main");
    let band = bounds(cx, "ssh-band");
    let save = bounds(cx, "ssh-save");
    assert!(inside(save, band) && above(band, room));
    assert!(
        bounds(cx, "ssh-shell-own").top() >= room.bottom(),
        "the form is taller than its room"
    );
    // A new size loses nothing that was typed.
    assert_eq!(field(&page, cx, SshField::Name), "typed before");

    // Back from the first field: the choice of the kind above it, the way
    // back, Cancel and Save in the band, then round to the last stop of the
    // form, the choice of a shell.
    cx.simulate_keystrokes("shift-tab shift-tab shift-tab shift-tab");
    let name = bounds(cx, "ssh-field-name");
    assert!(within(name, room), "the band needs no scrolling: {name:?}");
    cx.simulate_keystrokes("shift-tab");
    let shell = bounds(cx, "ssh-shell-own");
    assert!(within(shell, room), "{shell:?} in {room:?}");
    let name = bounds(cx, "ssh-field-name");
    assert!(name.bottom() <= room.top(), "the top is scrolled away");
    // The band is where it was, with Save in it.
    assert_eq!(bounds(cx, "ssh-band"), band);
    assert_eq!(bounds(cx, "ssh-save"), save);

    // And forward again, through the band and the choice of the kind, to
    // the first field.
    cx.simulate_keystrokes("tab tab tab tab tab");
    let name = bounds(cx, "ssh-field-name");
    assert!(within(name, room), "{name:?} in {room:?}");
    assert_eq!(bounds(cx, "ssh-main"), room, "the room itself stays");
    cx.simulate_input("!");
    assert_eq!(field(&page, cx, SshField::Name), "!");
}

#[gpui::test]
fn the_page_paints_no_background(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    list(&page, cx, vec![build_server(), lab(), pi()]);
    let room = bounds(cx, "ssh-page");
    // Every large area costs time on each key press when the window is
    // drawn in software: the page has text, frames and fields, a band of
    // one row and nothing behind the rest. That holds for the rail too.
    let limit = f32::from(room.size.height) / 8.;

    cx.focus(&page);
    assert!(shown(cx, "ssh-notes"), "the rail is in this frame");
    assert!(tallest_rectangle(cx) < limit, "{}", tallest_rectangle(cx));

    click(cx, "ssh-edit-1");
    assert!(shown(cx, "ssh-notes"), "the rail is in this frame");
    assert!(tallest_rectangle(cx) < limit, "{}", tallest_rectangle(cx));

    // And for the notes under the content of a narrow window.
    resize(cx, NARROW);
    assert!(shown(cx, "ssh-notes"));
    assert!(tallest_rectangle(cx) < limit, "{}", tallest_rectangle(cx));
}

#[gpui::test]
fn the_switch_for_the_hooks_of_a_host_goes_round_through_the_saved_profile(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);

    // Off by default, and what it does stands beside it.
    click(cx, "ssh-edit-0");
    assert!(shown(cx, "ssh-switch-hooks"));
    assert!(!draft(&page, cx).hooks);
    click(cx, "ssh-switch-hooks");
    assert!(draft(&page, cx).hooks);
    assert!(unsaved(&page, cx));
    click(cx, "ssh-save");
    let requests = saved(&events);
    assert_eq!(requests.len(), 1);
    assert!(requests[0].profile.hooks);
    assert!(!requests[0].profile.hooks_declined);
    page.update(cx, |page, cx| page.save_done(cx));

    // A profile that has it on shows it on; turned off and saved, it is off
    // and the "not for this host" of the offer is kept as it was.
    click(cx, "ssh-edit-1");
    assert!(draft(&page, cx).hooks);
    click(cx, "ssh-switch-hooks");
    click(cx, "ssh-save");
    let requests = saved(&events);
    assert_eq!(requests.len(), 2);
    assert!(!requests[1].profile.hooks);
    assert!(requests[1].profile.hooks_declined);
}

#[gpui::test]
fn a_saved_profile_leads_to_the_setup_of_its_hooks_and_a_new_one_says_to_save_first(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server()]);

    click(cx, "ssh-new");
    assert!(!shown(cx, "ssh-hooks-set-up"));
    assert!(shown(cx, "ssh-hooks-save-first"));
    click(cx, "ssh-cancel");

    click(cx, "ssh-edit-0");
    assert!(!shown(cx, "ssh-hooks-save-first"));
    // From the keyboard as well: the action stands after the switch.
    click(cx, "ssh-switch-hooks");
    click(cx, "ssh-switch-hooks");
    cx.simulate_keystrokes("tab enter");
    assert_eq!(
        *events.borrow(),
        [SshPageEvent::HooksSetUpRequested {
            id: "p-build".into()
        }]
    );
    // Asking writes nothing and saves nothing.
    assert!(saved(&events).is_empty());
}

// What a profile is for (`docs/SPEC.md`, "SSH und Persistenz", "Wofür ein
// Profil ist").

/// The build server as a server for maintenance, saved.
fn mail() -> SshProfile {
    SshProfile {
        id: "p-mail".into(),
        name: "Mail".into(),
        host: "mail.example.org".into(),
        user: "root".into(),
        purpose: Some(SshPurpose::Server),
        ..SshProfile::default()
    }
}

/// The profiles the page asked its owner to save, in order.
fn saved_profiles(events: &Events) -> Vec<SshProfile> {
    events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            SshPageEvent::SaveRequested(request) => Some(request.profile.clone()),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn a_new_profile_asks_what_it_is_for_and_chooses_nothing_by_itself(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    click(cx, "ssh-new");

    assert!(shown(cx, "ssh-purpose-agent-host"));
    assert!(shown(cx, "ssh-purpose-server"));
    assert_eq!(draft(&page, cx).purpose, None);
    // It is the first question of the form: above where the profile goes.
    assert!(above(
        bounds(cx, "ssh-purpose-server"),
        bounds(cx, "ssh-field-name")
    ));
    // Nothing chosen is nothing changed.
    assert!(!unsaved(&page, cx));
}

#[gpui::test]
fn the_kind_that_is_chosen_goes_into_the_profile(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    click(cx, "ssh-new");
    type_into(cx, "host", "mail.example.org");
    type_into(cx, "user", "root");

    click(cx, "ssh-purpose-server");
    assert_eq!(draft(&page, cx).purpose, Some(SshPurpose::Server));
    click(cx, "ssh-purpose-agent-host");
    assert_eq!(draft(&page, cx).purpose, Some(SshPurpose::AgentHost));
    click(cx, "ssh-save");

    let saved = saved_profiles(&events);
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].purpose, Some(SshPurpose::AgentHost));
    // An agent host looks for agents: what the form sends says so.
    assert!(saved[0].agent_host);
}

#[gpui::test]
fn the_kind_is_chosen_with_the_arrow_keys_from_nothing(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    click(cx, "ssh-new");
    // The keyboard to the choice without choosing: a click on an option
    // would choose it, so the way in is back with Tab from the first field.
    click(cx, "ssh-field-name");
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(draft(&page, cx).purpose, None, "the way in chooses nothing");

    cx.simulate_keystrokes("down");
    assert_eq!(draft(&page, cx).purpose, Some(SshPurpose::AgentHost));
    cx.simulate_keystrokes("down");
    assert_eq!(draft(&page, cx).purpose, Some(SshPurpose::Server));
    cx.simulate_keystrokes("up");
    assert_eq!(draft(&page, cx).purpose, Some(SshPurpose::AgentHost));
}

#[gpui::test]
fn a_new_profile_saved_without_a_kind_shows_why_at_the_choice(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    click(cx, "ssh-new");
    type_into(cx, "host", "mail.example.org");
    type_into(cx, "user", "root");
    click(cx, "ssh-save");
    // The page sends it; the core says what is wrong (`docs/SPEC.md`).
    assert_eq!(saved_profiles(&events).len(), 1);

    page.update(cx, |page, cx| {
        page.save_refused(vec![missing(SshField::Purpose)], cx)
    });

    assert!(shown(cx, "ssh-problem-purpose"));
    // Said at the choice, so not a second time under the band.
    assert!(!shown(cx, "ssh-not-saved"));
    let text = problem_text(missing(SshField::Purpose));
    assert!(!text.is_empty());
    assert_ne!(text, problem_text(missing(SshField::Name)));
    // Choosing clears it.
    click(cx, "ssh-purpose-server");
    assert!(!shown(cx, "ssh-problem-purpose"));
}

#[gpui::test]
fn a_server_has_the_search_for_agents_and_the_hooks_off_and_they_cannot_be_switched(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![mail()]);
    click(cx, "ssh-edit-0");

    // Both switches are there, off, and say why.
    assert!(shown(cx, "ssh-switch-agents") && shown(cx, "ssh-switch-hooks"));
    assert!(shown(cx, "ssh-agents-fixed"));
    assert!(shown(cx, "ssh-hooks-fixed"));
    click(cx, "ssh-switch-agents");
    click(cx, "ssh-switch-hooks");
    let profile = draft(&page, cx);
    assert!(!profile.agent_host && !profile.hooks);
    // Nothing to set up on a server.
    assert!(!shown(cx, "ssh-hooks-set-up"));
    // Nor to check: the switch for checking needs the hooks.
    assert!(!shown(cx, "ssh-switch-hooks-check"));

    // Made an agent host, the search for agents is on and fixed, and the
    // hooks can be switched.
    click(cx, "ssh-purpose-agent-host");
    assert!(draft(&page, cx).agent_host);
    click(cx, "ssh-switch-hooks");
    assert!(draft(&page, cx).hooks);
    assert!(shown(cx, "ssh-hooks-set-up"));
    click(cx, "ssh-save");
    let saved = saved_profiles(&events);
    assert_eq!(saved[0].purpose, Some(SshPurpose::AgentHost));
    assert!(saved[0].agent_host && saved[0].hooks);
}

#[gpui::test]
fn a_profile_without_a_kind_keeps_its_switches_and_is_invited_quietly_to_choose(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server()]);

    // The list says once, in the notes, that a kind can be chosen.
    assert!(shown(cx, "ssh-choose-kind"));
    click(cx, "ssh-edit-0");
    assert_eq!(draft(&page, cx).purpose, None);
    assert!(shown(cx, "ssh-purpose-not-chosen"));
    // The switch for agents works as before.
    click(cx, "ssh-switch-agents");
    assert!(draft(&page, cx).agent_host);
    // Saved without a choice: the page sends it as it is.
    click(cx, "ssh-save");
    let saved = saved_profiles(&events);
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].purpose, None);
    assert!(saved[0].agent_host);
}

#[gpui::test]
fn a_list_of_profiles_that_all_have_a_kind_invites_nothing_and_marks_a_server(
    cx: &mut TestAppContext,
) {
    let (page, cx, _events) = open(cx);
    let agents = SshProfile {
        purpose: Some(SshPurpose::AgentHost),
        agent_host: true,
        ..build_server()
    };
    list(&page, cx, vec![agents, mail()]);

    assert!(!shown(cx, "ssh-choose-kind"));
    let rows = rows(&page, cx);
    assert_eq!(rows[0].purpose, Some(SshPurpose::AgentHost));
    assert_eq!(rows[1].purpose, Some(SshPurpose::Server));
    // The server says so in its row, inside its name column; the agent
    // host, the usual case, carries no mark.
    assert!(!shown(cx, "ssh-server-0"));
    assert!(inside(bounds(cx, "ssh-server-1"), bounds(cx, "ssh-row-1")));
}

#[gpui::test]
fn the_choice_of_the_kind_fits_the_page_at_both_text_sizes(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    for (pixels, window) in [(14, WIDE), (20, WIDE), (14, NARROW), (20, NARROW)] {
        let text_size = mimir_ui::theme::TextSize::from_pixels(pixels).expect("a step");
        cx.update(|window, _| mimir_ui::theme::apply_text_size(text_size, window));
        resize(cx, window);
        list(&page, cx, vec![mail()]);
        click(cx, "ssh-edit-0");
        cx.run_until_parked();

        let main = bounds(cx, "ssh-main");
        for option in ["ssh-purpose-agent-host", "ssh-purpose-server"] {
            let shown_at = bounds(cx, option);
            assert!(
                shown_at.left() >= main.left() && shown_at.right() <= main.right() + px(HAIRLINE),
                "{option} at {pixels} in {window:?}: {shown_at:?} in {main:?}"
            );
        }
        // Two short names in a row; what they mean is a note.
        let (agents, server) = (
            bounds(cx, "ssh-purpose-agent-host"),
            bounds(cx, "ssh-purpose-server"),
        );
        assert!(
            left_of(agents, server) || above(agents, server),
            "{agents:?} before {server:?}"
        );
        click(cx, "ssh-cancel");
        cx.run_until_parked();
    }
}

#[gpui::test]
fn the_record_of_a_host_is_on_by_default_and_prompts_need_the_record(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);

    click(cx, "ssh-edit-0");
    // What was done, by default, with what it means beside it.
    assert!(shown(cx, "ssh-switch-record"));
    assert!(shown(cx, "ssh-switch-record-prompts"));
    assert_eq!(
        draft(&page, cx).hooks_record,
        mimir_proto::RecordLevel::Actions
    );
    // Prompts and answers: on (after the question, which has a test of its
    // own) and off again.
    click(cx, "ssh-switch-record-prompts");
    click(cx, "ssh-record-prompts-yes");
    assert_eq!(
        draft(&page, cx).hooks_record,
        mimir_proto::RecordLevel::Prompts
    );
    // Without the record there are no prompts either.
    click(cx, "ssh-switch-record");
    assert_eq!(draft(&page, cx).hooks_record, mimir_proto::RecordLevel::Off);
    click(cx, "ssh-switch-record-prompts");
    assert_eq!(draft(&page, cx).hooks_record, mimir_proto::RecordLevel::Off);
    click(cx, "ssh-switch-record");
    click(cx, "ssh-switch-record-prompts");
    click(cx, "ssh-record-prompts-yes");
    click(cx, "ssh-save");
    let requests = saved(&events);
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].profile.hooks_record,
        mimir_proto::RecordLevel::Prompts
    );
    // The warning stands in both languages.
    for locale in ["de", "en"] {
        for key in [
            "ssh.record",
            "ssh.record_help",
            "ssh.record_prompts",
            "ssh.record_prompts_warning",
            "ssh.record_prompts_needs_record",
        ] {
            let text = mimir_ui::text(key, locale);
            assert!(!text.is_empty() && text != key, "{key} in {locale}");
        }
    }
}

// The way of the login and the SSH keys of Mimir (`docs/SPEC.md`,
// "SSH-Schlüssel: auf dem Hardware-Schlüssel und im Tresor").

use mimir_proto::ssh::{OtherKeysAnswer, SshKeyInfo, SshKeyKind, SshLogin};
use mimir_ui::ssh_page::LoginWay;

const VAULT_KEY: &str = "0123456789abcdef0123456789abcdef"; // gitleaks:allow (test dummy, an id of no key)
const HARDWARE_KEY: &str = "fedcba9876543210fedcba9876543210"; // gitleaks:allow (test dummy, an id of no key)

/// A key in the vault and one on a hardware key, as the core lists them.
/// The lines are made up and no keys of anyone.
fn ssh_keys() -> Vec<SshKeyInfo> {
    let key = |id: &str, name: &str, kind, line: &str| {
        SshKeyInfo {
        id: id.to_owned(),
        name: name.to_owned(),
        kind,
        fingerprint: format!("SHA256:{}", "A".repeat(43)),
        public_key: line.to_owned(),
        install_command: format!(
            "umask 077; mkdir -p ~/.ssh && chmod 700 ~/.ssh && grep -qxF '{line}' ~/.ssh/authorized_keys 2>/dev/null || printf '%s\\n' '{line}' >> ~/.ssh/authorized_keys; chmod 600 ~/.ssh/authorized_keys"
        ),
        standing: mimir_proto::ssh::SshKeyStanding::Checked,
    }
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

fn with_keys(page: &Entity<SshPage>, cx: &mut VisualTestContext) {
    page.update(cx, |page, cx| page.set_ssh_keys(ssh_keys(), cx));
}

#[gpui::test]
fn the_login_offers_four_ways_and_a_way_with_a_key_takes_one_of_its_kind(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    with_keys(&page, cx);
    click(cx, "ssh-new");
    for way in [
        "ssh-way-configured",
        "ssh-way-stored",
        "ssh-way-hardware-key",
        "ssh-way-vault-key",
    ] {
        assert!(shown(cx, way), "{way}");
    }
    // A new profile logs in as OpenSSH is set up, as every profile did.
    assert_eq!(
        page.read_with(cx, |page, _| page.login_way()),
        Some(LoginWay::Configured)
    );
    assert_eq!(draft(&page, cx).login, SshLogin::Configured);

    click(cx, "ssh-way-vault-key");
    // The key of the vault is taken, the fields of the user's own login go.
    assert_eq!(
        draft(&page, cx).login,
        SshLogin::VaultKey {
            key: VAULT_KEY.to_owned(),
            ignore_forward_agent: false
        }
    );
    assert!(shown(cx, "ssh-login-key-0") && !shown(cx, "ssh-login-key-1"));
    for hidden in ["ssh-auth-agent", "ssh-field-key-path", "ssh-field-password"] {
        assert!(!shown(cx, hidden), "{hidden}");
    }
    assert!(shown(cx, "ssh-switch-ignore-forward"));

    click(cx, "ssh-way-hardware-key");
    assert_eq!(
        draft(&page, cx).login,
        SshLogin::HardwareKey {
            key: HARDWARE_KEY.to_owned()
        }
    );
    // Only a key in the vault has an agent to forward.
    assert!(!shown(cx, "ssh-switch-ignore-forward"));

    click(cx, "ssh-way-configured");
    assert_eq!(draft(&page, cx).login, SshLogin::Configured);
    assert!(shown(cx, "ssh-auth-agent"));
}

#[gpui::test]
fn a_profile_with_a_kept_secret_logs_in_the_stored_way(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    let kept = vec![KeptSecret {
        id: "p-pw".into(),
        slot: SecretSlot::Login,
    }];
    page.update(cx, |page, cx| {
        page.set_profiles(vec![build_server(), with_password()], kept, cx)
    });

    click(cx, "ssh-edit-1");
    assert_eq!(
        page.read_with(cx, |page, _| page.login_way()),
        Some(LoginWay::Stored)
    );
    // Nothing of the stored data changes: the way is the core's one way.
    assert_eq!(draft(&page, cx), with_password());
    click(cx, "ssh-cancel");

    click(cx, "ssh-edit-0");
    assert_eq!(
        page.read_with(cx, |page, _| page.login_way()),
        Some(LoginWay::Configured)
    );
    // The stored way asks for a password or passphrase, never the agent.
    click(cx, "ssh-way-stored");
    assert_eq!(draft(&page, cx).auth, SshAuth::Password);
    assert!(shown(cx, "ssh-field-password"));
}

#[gpui::test]
fn going_ahead_although_the_settings_forward_the_agent_is_set_only_after_the_warning(
    cx: &mut TestAppContext,
) {
    let (page, cx, _events) = open(cx);
    with_keys(&page, cx);
    click(cx, "ssh-new");
    click(cx, "ssh-way-vault-key");
    let ignores = |page: &Entity<SshPage>, cx: &mut VisualTestContext| {
        matches!(
            draft(page, cx).login,
            SshLogin::VaultKey {
                ignore_forward_agent: true,
                ..
            }
        )
    };

    click(cx, "ssh-switch-ignore-forward");
    assert!(!ignores(&page, cx), "not before the answer");
    assert!(shown(cx, "ssh-ignore-forward-yes") && shown(cx, "ssh-ignore-forward-no"));
    click(cx, "ssh-ignore-forward-no");
    assert!(!ignores(&page, cx));

    click(cx, "ssh-switch-ignore-forward");
    click(cx, "ssh-ignore-forward-yes");
    assert!(ignores(&page, cx));
    // Off again at once: that is the safe way.
    click(cx, "ssh-switch-ignore-forward");
    assert!(!ignores(&page, cx));
    assert!(!shown(cx, "ssh-ignore-forward-yes"));
}

#[gpui::test]
fn the_answer_about_other_keys_is_shown_for_a_chosen_key_and_kept_only_when_chosen(
    cx: &mut TestAppContext,
) {
    let (page, cx, _events) = open(cx);
    with_keys(&page, cx);
    click(cx, "ssh-new");
    // The way as set up with the agent has no chosen key: nothing to ask.
    assert!(!shown(cx, "ssh-other-keys-ask"));
    click(cx, "ssh-way-vault-key");
    // Asked every time until the user keeps an answer.
    assert!(shown(cx, "ssh-other-keys-ask"));
    assert_eq!(draft(&page, cx).other_keys, None);
    click(cx, "ssh-other-keys-only");
    assert_eq!(
        draft(&page, cx).other_keys,
        Some(OtherKeysAnswer::OnlyChosen)
    );
    click(cx, "ssh-other-keys-as-configured");
    assert_eq!(
        draft(&page, cx).other_keys,
        Some(OtherKeysAnswer::AsConfigured)
    );
    // Back to a way without a chosen key: the answer is not kept.
    click(cx, "ssh-way-configured");
    assert!(!shown(cx, "ssh-other-keys-ask"));
    assert_eq!(draft(&page, cx).other_keys, None);
}

#[gpui::test]
fn the_copy_buttons_put_exactly_the_command_or_the_public_key_on_the_clipboard(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx);
    with_keys(&page, cx);
    click(cx, "ssh-new");
    click(cx, "ssh-way-vault-key");
    let key = ssh_keys().remove(0);

    click(cx, "ssh-key-command-0");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some(key.install_command.as_str()));
    assert!(!key.install_command.contains('\n'));
    click(cx, "ssh-key-public-0");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some(key.public_key.as_str()));
    // Copying asks nothing of the owner.
    assert_eq!(*events.borrow(), []);
}

/// Finding SF-2 of the audit of 25 December 2026: the page offered the
/// command of whatever the entry of a key said, also where the entry was
/// not the key in the vault. Fails where `key_actions` builds the buttons
/// of the command, the public key or "into the pane" for a key that is not
/// `SshKeyStanding::Checked`, or does not say why there are none.
#[gpui::test]
fn a_key_that_is_not_checked_against_the_vault_offers_nothing_to_put_on_a_host(
    cx: &mut TestAppContext,
) {
    use mimir_proto::ssh::SshKeyStanding;

    let (page, cx, _events) = open(cx);
    // As the core sends such a key: without command and public key.
    let mut keys = ssh_keys();
    keys[0].standing = SshKeyStanding::NotTheVaultKey;
    keys[0].install_command = String::new();
    keys[0].public_key = String::new();
    page.update(cx, |page, cx| {
        page.set_ssh_keys(keys, cx);
        page.set_paste_target(true, cx);
    });
    cx.run_until_parked();
    click(cx, "ssh-new");
    click(cx, "ssh-way-vault-key");
    assert!(shown(cx, "ssh-key-standing"), "it says why");
    for offered in [
        "ssh-key-command-0",
        "ssh-key-public-0",
        "ssh-key-into-pane-0",
    ] {
        assert!(!shown(cx, offered), "{offered}");
    }
    // It can still be deleted.
    assert!(shown(cx, "ssh-key-delete-0"));
    // Each standing but "checked" has its words.
    use mimir_ui::ssh_page::key_standing_text;
    assert!(key_standing_text(SshKeyStanding::Checked).is_none());
    assert!(key_standing_text(SshKeyStanding::NotCheckable).is_some());
    assert!(key_standing_text(SshKeyStanding::NotTheVaultKey).is_some());
    // A key that claims a command without being checked gives none either.
    let mut claimed = ssh_keys().remove(0);
    claimed.standing = SshKeyStanding::NotTheVaultKey;
    assert_eq!(claimed.command(), None);
    assert_eq!(claimed.checked_public_key(), None);
    assert!(ssh_keys().remove(0).command().is_some());
}

#[gpui::test]
fn into_the_pane_is_offered_only_where_there_is_a_pane_and_is_the_owners_to_do(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx);
    with_keys(&page, cx);
    click(cx, "ssh-new");
    click(cx, "ssh-way-vault-key");
    assert!(!shown(cx, "ssh-key-into-pane-0"), "no pane, no offer");

    page.update(cx, |page, cx| page.set_paste_target(true, cx));
    cx.run_until_parked();
    click(cx, "ssh-key-into-pane-0");
    assert_eq!(
        *events.borrow(),
        [SshPageEvent::KeyIntoPaneRequested {
            id: VAULT_KEY.to_owned()
        }]
    );
}

#[gpui::test]
fn deleting_a_key_asks_first_and_says_that_its_line_stays_on_the_hosts(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    with_keys(&page, cx);
    click(cx, "ssh-new");
    click(cx, "ssh-way-hardware-key");

    click(cx, "ssh-key-delete-0");
    assert_eq!(*events.borrow(), [], "asked first");
    assert!(shown(cx, "ssh-key-delete-yes-0") && shown(cx, "ssh-key-delete-no-0"));
    click(cx, "ssh-key-delete-no-0");
    assert_eq!(*events.borrow(), []);
    click(cx, "ssh-key-delete-0");
    click(cx, "ssh-key-delete-yes-0");
    assert_eq!(
        *events.borrow(),
        [SshPageEvent::DeleteKeyRequested {
            id: HARDWARE_KEY.to_owned()
        }]
    );
    // The question says that the line stays on the hosts, in both languages.
    for locale in ["de", "en"] {
        let text = mimir_ui::text("ssh_keys.delete_question", locale);
        assert!(text.contains("authorized_keys"), "{locale}: {text}");
    }
}

#[gpui::test]
fn a_key_is_made_with_the_name_in_its_field_and_never_without_one(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    click(cx, "ssh-new");
    click(cx, "ssh-way-vault-key");
    // Without a key of this kind the page says how to get one.
    assert!(shown(cx, "ssh-login-keys-none"));

    click(cx, "ssh-make-vault-key");
    assert_eq!(*events.borrow(), [], "no name, nothing made");
    assert!(page.read_with(cx, |page, _| page.key_said().is_some()));

    type_into(cx, "key-name", "Laptop");
    click(cx, "ssh-make-vault-key");
    click(cx, "ssh-way-hardware-key");
    type_into(cx, "key-name", "Stick");
    click(cx, "ssh-make-hardware-key");
    assert_eq!(
        *events.borrow(),
        [
            SshPageEvent::MakeVaultKeyRequested {
                name: "Laptop".to_owned()
            },
            SshPageEvent::MakeHardwareKeyRequested {
                name: "Stick".to_owned()
            },
        ]
    );
}

#[gpui::test]
fn the_hardware_key_is_recommended_to_whoever_opens_the_vault_with_one(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    let plain = page.read_with(cx, |page, _| page.way_label(LoginWay::HardwareKey));
    page.update(cx, |page, cx| page.set_hardware_key_recommended(true, cx));
    let recommended = page.read_with(cx, |page, _| page.way_label(LoginWay::HardwareKey));
    assert_ne!(plain, recommended);
    assert!(recommended.contains(&plain));
    // The key in the vault is not recommended over it.
    assert_eq!(
        page.read_with(cx, |page, _| page.way_label(LoginWay::VaultKey)),
        ssh_page::way_text(LoginWay::VaultKey)
    );
}

// "Verbindung testen" and "Profil duplizieren" (docs/SPEC.md).

/// The name of a copy of the profile with this name, in either language.
fn copy_names(name: &str) -> [String; 2] {
    ["en", "de"].map(|locale| mimir_ui::text("ssh.copy_name", locale).replace("%{name}", name))
}

#[gpui::test]
fn a_saved_profile_offers_a_test_of_its_connection(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);

    // A new profile has nothing to test and nothing to copy.
    click(cx, "ssh-new");
    assert!(!shown(cx, "ssh-test") && !shown(cx, "ssh-duplicate"));
    click(cx, "ssh-cancel");

    click(cx, "ssh-edit-0");
    // Under the login, in the main part, not in the band.
    let test = bounds(cx, "ssh-test");
    assert!(inside(test, bounds(cx, "ssh-main")));
    assert!(!inside(test, bounds(cx, "ssh-band")));
    assert!(shown(cx, "ssh-duplicate"));

    click(cx, "ssh-test");

    // The page tests nothing itself: the owner is asked, for this profile.
    assert_eq!(
        *events.borrow(),
        [SshPageEvent::TestRequested {
            id: "p-build".into()
        }]
    );
}

#[gpui::test]
fn duplicate_opens_a_new_profile_with_the_same_settings_and_no_secret(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    let kept = vec![KeptSecret {
        id: "p-lab".into(),
        slot: SecretSlot::Login,
    }];
    page.update(cx, |page, cx| {
        page.set_profiles(vec![build_server(), lab()], kept, cx)
    });
    click(cx, "ssh-edit-1");
    assert_eq!(draft(&page, cx).id, "p-lab");

    click(cx, "ssh-duplicate");

    // A new profile, not saved yet, with every setting of the saved one
    // and "(copy)" behind its name.
    assert_eq!(view(&page, cx), SshView::Editor);
    let copy = draft(&page, cx);
    assert!(copy_names("Lab").contains(&copy.name), "{}", copy.name);
    assert_eq!(
        copy,
        SshProfile {
            id: String::new(),
            name: copy.name.clone(),
            ..lab()
        }
    );
    // The kept password of the original is not the copy's: nothing to
    // forget, and the page says that it did not come along.
    assert!(!shown(cx, "ssh-forget"));
    assert!(shown(cx, "ssh-copy-notice"));
    // Nothing was asked of the owner: the copy is saved with Save.
    assert_eq!(*events.borrow(), []);
    // A new profile: no test and no copy of the copy before it is saved.
    assert!(!shown(cx, "ssh-test") && !shown(cx, "ssh-duplicate"));
    assert_eq!(rows(&page, cx).len(), 2);
}

#[gpui::test]
fn test_and_duplicate_wait_until_the_changes_are_saved(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server()]);
    click(cx, "ssh-edit-0");
    assert!(shown(cx, "ssh-test"));

    type_into(cx, "host", "elsewhere.example.org");

    // What would be tested or copied is the profile as it is saved, not
    // what is typed: the page says to save first.
    assert!(unsaved(&page, cx));
    assert!(!shown(cx, "ssh-test") && !shown(cx, "ssh-duplicate"));
    assert!(shown(cx, "ssh-check-save-first"));
    assert_eq!(*events.borrow(), []);
}

// What the lead found in the built program on 22 December 2026. The look in
// narrow windows, at both text sizes and in both languages, has its tests
// in `ssh_page_fit.rs`.

#[gpui::test]
fn duplicate_stands_in_the_band_and_the_test_keeps_its_own_sentence(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    list(&page, cx, vec![build_server(), lab()]);
    click(cx, "ssh-edit-0");

    // Duplicate acts on the whole profile: in the band, with Save.
    let band = bounds(cx, "ssh-band");
    assert!(inside(bounds(cx, "ssh-duplicate"), band));
    assert!(inside(bounds(cx, "ssh-save"), band));
    // The test of the connection stays under the login, alone with what
    // it does.
    let test = bounds(cx, "ssh-test");
    assert!(inside(test, bounds(cx, "ssh-main")));
    assert!(!inside(
        bounds(cx, "ssh-duplicate"),
        bounds(cx, "ssh-check")
    ));
    assert!(shown(cx, "ssh-test-help"));
    for locale in ["de", "en"] {
        let help = mimir_ui::text("ssh.test_help", locale);
        let duplicate = mimir_ui::text("ssh.duplicate", locale);
        assert!(!help.contains(&duplicate), "{locale}: {help}");
    }

    // The band is read first: from the first field back over the choice of
    // the kind and the way back to Duplicate, and Enter there copies.
    click(cx, "ssh-field-name");
    cx.simulate_keystrokes("shift-tab shift-tab shift-tab enter");
    let copy = draft(&page, cx);
    assert_eq!(copy.id, "");
    assert!(
        copy_names("Build server").contains(&copy.name),
        "{}",
        copy.name
    );
    // A copy that is not saved is not offered to be copied again.
    assert!(!shown(cx, "ssh-duplicate"));
}

#[gpui::test]
fn prompts_are_recorded_only_after_the_question_and_off_goes_without_one(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(&page, cx, vec![build_server()]);
    click(cx, "ssh-edit-0");
    let level = |page: &Entity<SshPage>, cx: &mut VisualTestContext| draft(page, cx).hooks_record;
    assert_eq!(level(&page, cx), mimir_proto::RecordLevel::Actions);

    // The switch asks first, in place, and changes nothing yet.
    click(cx, "ssh-switch-record-prompts");
    assert_eq!(level(&page, cx), mimir_proto::RecordLevel::Actions);
    for part in [
        "ssh-record-prompts-question",
        "ssh-record-prompts-yes",
        "ssh-record-prompts-no",
    ] {
        assert!(shown(cx, part), "{part}");
    }
    // The keyboard is on "Keep off": Enter keeps it off and takes the
    // question back.
    cx.simulate_keystrokes("enter");
    assert_eq!(level(&page, cx), mimir_proto::RecordLevel::Actions);
    assert!(!shown(cx, "ssh-record-prompts-question"));

    // The keyboard is back on the switch. Enter on it alone asks again and
    // never switches it on; a second Enter is on "Keep off" again.
    cx.simulate_keystrokes("enter");
    assert_eq!(level(&page, cx), mimir_proto::RecordLevel::Actions);
    assert!(shown(cx, "ssh-record-prompts-question"));
    cx.simulate_keystrokes("enter");
    assert_eq!(level(&page, cx), mimir_proto::RecordLevel::Actions);

    // Only the yes records prompts.
    click(cx, "ssh-switch-record-prompts");
    click(cx, "ssh-record-prompts-yes");
    assert_eq!(level(&page, cx), mimir_proto::RecordLevel::Prompts);
    // Off goes at once, without a question.
    click(cx, "ssh-switch-record-prompts");
    assert_eq!(level(&page, cx), mimir_proto::RecordLevel::Actions);
    assert!(!shown(cx, "ssh-record-prompts-question"));
    // Nothing of this was asked of the owner.
    assert_eq!(*events.borrow(), []);

    // The question and its answers in both languages.
    for locale in ["de", "en"] {
        for key in [
            "ssh.record_prompts_question",
            "ssh.record_prompts_yes",
            "ssh.record_prompts_no",
        ] {
            let text = mimir_ui::text(key, locale);
            assert!(!text.is_empty() && text != key, "{key} in {locale}");
        }
    }
}

#[gpui::test]
fn the_logins_of_openssh_are_a_named_group_under_their_way(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    with_keys(&page, cx);
    click(cx, "ssh-new");

    // A small name over the three logins, and the group stands in from the
    // four ways: it is no fifth way.
    let name = bounds(cx, "ssh-auth-group-name");
    let agent = bounds(cx, "ssh-auth-agent");
    assert!(above(name, agent), "{name:?} {agent:?}");
    assert!(above(bounds(cx, "ssh-way-configured"), name));
    assert!(
        agent.left() > bounds(cx, "ssh-way-configured").left(),
        "{agent:?} is not indented"
    );
    assert!(inside(agent, bounds(cx, "ssh-auth-group")));
    // The stored way has the group too; a way with a key has none.
    click(cx, "ssh-way-stored");
    assert!(shown(cx, "ssh-auth-group-name"));
    click(cx, "ssh-way-vault-key");
    assert!(!shown(cx, "ssh-auth-group") && !shown(cx, "ssh-auth-group-name"));

    // "SSH agent", and its help keeps that a hardware key in the agent
    // asks for a touch.
    assert_eq!(mimir_ui::text("ssh.auth_agent", "en"), "SSH agent");
    assert_eq!(mimir_ui::text("ssh.auth_agent", "de"), "SSH-Agent");
    assert!(mimir_ui::text("ssh.auth_agent_help", "en").contains("hardware key"));
    assert!(mimir_ui::text("ssh.auth_agent_help", "de").contains("Hardware-Schlüssel"));
    assert_eq!(
        mimir_ui::text("ssh.auth_group", "en"),
        "How OpenSSH logs in"
    );
    assert_eq!(
        mimir_ui::text("ssh.auth_group", "de"),
        "Wie OpenSSH sich anmeldet"
    );
}

#[gpui::test]
fn where_secrets_are_kept_is_said_only_where_the_profile_keeps_one(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    with_keys(&page, cx);
    click(cx, "ssh-new");

    // The agent keeps no secret: nothing to say about the vault.
    assert!(!shown(cx, "ssh-keyring-missing"));
    click(cx, "ssh-way-stored");
    assert!(shown(cx, "ssh-keyring-missing"));
    click(cx, "ssh-way-hardware-key");
    assert!(!shown(cx, "ssh-keyring-missing"));
    click(cx, "ssh-way-vault-key");
    assert!(!shown(cx, "ssh-keyring-missing"));
    // A key file has a passphrase to keep.
    click(cx, "ssh-way-configured");
    click(cx, "ssh-auth-key");
    assert!(shown(cx, "ssh-keyring-missing"));
    // So has a jump host with a password, whatever the target does.
    click(cx, "ssh-auth-agent");
    assert!(!shown(cx, "ssh-keyring-missing"));
    click(cx, "ssh-switch-jump");
    click(cx, "ssh-jump-auth-password");
    assert!(shown(cx, "ssh-keyring-missing"));
    assert_eq!(
        page.read_with(cx, |page, _| page.login_way()),
        Some(LoginWay::Configured)
    );
}

#[gpui::test]
fn the_keys_of_a_way_stand_in_a_row_named_key(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    click(cx, "ssh-new");
    click(cx, "ssh-way-vault-key");
    // No key yet: the sentence stands in the row, beside its name.
    let name = bounds(cx, "ssh-login-keys-name");
    let none = bounds(cx, "ssh-login-keys-none");
    assert!(inside(none, bounds(cx, "ssh-login-keys")));
    assert!(left_of(name, none), "{name:?} {none:?}");

    with_keys(&page, cx);
    let key = bounds(cx, "ssh-login-key-0");
    assert!(inside(key, bounds(cx, "ssh-login-keys")));
    assert!(left_of(bounds(cx, "ssh-login-keys-name"), key));
    for (locale, word) in [("en", "Key"), ("de", "Schlüssel")] {
        assert_eq!(mimir_ui::text("ssh_keys.key", locale), word);
    }
}

/// A key in the vault with this id and name, else like the one of
/// [`ssh_keys`].
fn vault_key(id: &str, name: &str) -> SshKeyInfo {
    SshKeyInfo {
        id: id.to_owned(),
        name: name.to_owned(),
        ..ssh_keys().remove(0)
    }
}

const OTHER_VAULT_KEY: &str = "1111111111111111aaaaaaaaaaaaaaaa"; // gitleaks:allow (test dummy, an id of no key)

#[gpui::test]
fn a_key_made_from_the_editor_is_chosen_once_it_is_listed(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    let old = vault_key(VAULT_KEY, "Old");
    page.update(cx, |page, cx| page.set_ssh_keys(vec![old.clone()], cx));
    click(cx, "ssh-new");
    click(cx, "ssh-way-vault-key");
    // The way takes the key there is.
    assert_eq!(
        draft(&page, cx).login,
        SshLogin::VaultKey {
            key: VAULT_KEY.to_owned(),
            ignore_forward_agent: false
        }
    );

    type_into(cx, "key-name", "Laptop");
    click(cx, "ssh-make-vault-key");
    // A list without it changes nothing: the key is not there yet.
    page.update(cx, |page, cx| page.set_ssh_keys(vec![old.clone()], cx));
    assert!(
        matches!(draft(&page, cx).login, SshLogin::VaultKey { ref key, .. } if key == VAULT_KEY)
    );
    // Once listed it is chosen, as a click on it would choose it.
    let new = vault_key(OTHER_VAULT_KEY, "Laptop");
    page.update(cx, |page, cx| page.set_ssh_keys(vec![old.clone(), new], cx));
    assert_eq!(
        draft(&page, cx).login,
        SshLogin::VaultKey {
            key: OTHER_VAULT_KEY.to_owned(),
            ignore_forward_agent: false
        }
    );
    // Chosen once: the user can choose another afterwards, and a later
    // list does not take it back.
    click(cx, "ssh-login-key-0");
    page.update(cx, |page, cx| {
        let new = vault_key(OTHER_VAULT_KEY, "Laptop");
        page.set_ssh_keys(vec![old.clone(), new], cx)
    });
    assert!(
        matches!(draft(&page, cx).login, SshLogin::VaultKey { ref key, .. } if key == VAULT_KEY)
    );

    // On the hardware key the same, through ssh-keygen in a pane.
    click(cx, "ssh-way-hardware-key");
    assert!(shown(cx, "ssh-login-keys-none"));
    type_into(cx, "key-name", "Stick");
    click(cx, "ssh-make-hardware-key");
    with_keys(&page, cx);
    assert_eq!(
        draft(&page, cx).login,
        SshLogin::HardwareKey {
            key: HARDWARE_KEY.to_owned()
        }
    );
}

#[gpui::test]
fn the_question_before_a_key_is_deleted_names_it_and_the_keyboard_keeps_it(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx);
    with_keys(&page, cx);
    click(cx, "ssh-new");
    click(cx, "ssh-way-vault-key");

    click(cx, "ssh-key-delete-0");
    assert!(shown(cx, "ssh-key-delete-question-0"));
    // Enter after the click is no way to delete a key.
    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), []);
    assert!(!shown(cx, "ssh-key-delete-question-0"));
    assert!(shown(cx, "ssh-login-key-0"));

    // It names the key and says what deleting does, in both languages.
    for locale in ["de", "en"] {
        let text = mimir_ui::text("ssh_keys.delete_question", locale);
        assert!(text.contains("%{name}"), "{locale}: {text}");
        assert!(text.contains("authorized_keys"), "{locale}: {text}");
    }
    assert!(
        mimir_ui::text("ssh_keys.delete_question", "en").contains("cannot make the same key again")
    );
    assert!(mimir_ui::text("ssh_keys.delete_question", "de").contains("nicht wieder anlegen"));
}

#[gpui::test]
fn the_override_of_the_forwarding_says_that_nothing_is_forwarded_either_way(
    cx: &mut TestAppContext,
) {
    let (page, cx, _events) = open(cx);
    with_keys(&page, cx);
    click(cx, "ssh-new");
    click(cx, "ssh-way-vault-key");
    click(cx, "ssh-switch-ignore-forward");
    // The warning is the question, read whole; the keyboard is on "Do not
    // override".
    assert!(shown(cx, "ssh-ignore-forward-question"));
    cx.simulate_keystrokes("enter");
    assert!(!matches!(
        draft(&page, cx).login,
        SshLogin::VaultKey {
            ignore_forward_agent: true,
            ..
        }
    ));

    // Help and warning say the same: nothing is forwarded on this
    // connection either way; no danger of a forwarded agent is claimed.
    for (locale, nothing, danger) in [
        ("en", "forwards nothing", "could use your own agent"),
        ("de", "nichts weiter", "könnte deinen eigenen Agenten"),
    ] {
        for key in [
            "ssh_keys.ignore_forward_help",
            "ssh_keys.ignore_forward_warning",
        ] {
            let text = mimir_ui::text(key, locale);
            assert!(text.contains(nothing), "{key} in {locale}: {text}");
            assert!(!text.contains(danger), "{key} in {locale}: {text}");
        }
    }
}

#[gpui::test]
fn a_profile_without_a_kind_carries_a_quiet_mark_in_its_row(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    let agents = SshProfile {
        purpose: Some(SshPurpose::AgentHost),
        agent_host: true,
        ..lab()
    };
    list(&page, cx, vec![build_server(), mail(), agents]);

    // Without a kind: the mark in its row, under its name.
    assert!(inside(
        bounds(cx, "ssh-no-kind-0"),
        bounds(cx, "ssh-name-0")
    ));
    // A server has its own mark, an agent host none.
    assert!(!shown(cx, "ssh-no-kind-1") && shown(cx, "ssh-server-1"));
    assert!(!shown(cx, "ssh-no-kind-2") && !shown(cx, "ssh-server-2"));
    assert_eq!(mimir_ui::text("tag.no_kind", "en"), "no kind");
    assert_eq!(mimir_ui::text("tag.no_kind", "de"), "ohne Art");
}

/// `docs/SPEC.md`, "Jede Meldung lässt sich schließen": the refusal under
/// the band closes, and the form stays. Fails without `close_said`.
#[gpui::test]
fn what_a_refused_save_says_can_be_closed(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    click(cx, "ssh-new");
    click(cx, "ssh-save");
    page.update(cx, |page, cx| page.save_refused(Vec::new(), cx));
    click(cx, "ssh-not-saved-close");
    assert!(!shown(cx, "ssh-not-saved"));
    assert_eq!(view(&page, cx), SshView::Editor);
    page.update(cx, |page, cx| page.save_refused(Vec::new(), cx));
    assert!(shown(cx, "ssh-not-saved"));
}
