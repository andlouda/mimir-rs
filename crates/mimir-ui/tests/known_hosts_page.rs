//! The page "Known hosts" (docs/SPEC.md, "Seite 'Bekannte Hosts' und ein
//! geänderter Host-Schlüssel"; owner's decision D12): whose file a key is
//! in, both fingerprints of a host whose key changed, and that nothing goes
//! without the end of the new one typed.
//!
//! Things are found by the names the page gives them. The tests run in
//! English. The keys belong to nobody.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    px, size, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualContext, VisualTestContext,
};
use mimir_proto::ssh::{HostKeyFingerprint, KeyToldBy, KnownHostKey, KnownHostsCheck};
use mimir_proto::PaneId;
use mimir_ui::known_hosts_page::{
    self, names_text, place_text, removal_command, Changed, Known, KnownHostsEvent, KnownHostsPage,
};
use mimir_ui::theme::{self, TextSize};

type Events = Rc<RefCell<Vec<KnownHostsEvent>>>;

const SENT: &str = "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s";
const OLD: &str = "SHA256:OEaftQOTYgiiV5C8cxFx/Fzjgx0qqRsd3x9irWGayPY";
/// The end of [`SENT`], as the user reads it at the host.
const END: &str = "Cvj3tD2s";
const OWN: &str = "/home/dev/.local/share/mimir-rs/known_hosts";
const USERS: &str = "/home/dev/.ssh/known_hosts";
const HOST: &str = "[build.example]:2222";
/// The page beside the sidebar of a small window, and a wide one.
const NARROW: f32 = 320.;
const WIDE: f32 = 1600.;

fn print(text: &str) -> HostKeyFingerprint {
    HostKeyFingerprint::parse(text).expect("its form")
}

fn key(own: bool, line: u32, names: &[&str]) -> KnownHostKey {
    KnownHostKey {
        file: if own { OWN } else { USERS }.to_owned(),
        own,
        line,
        names: names.iter().map(|name| (*name).to_owned()).collect(),
        host: (!own).then(|| HOST.to_owned()),
        kind: "ssh-ed25519".to_owned(),
        fingerprint: print(OLD),
    }
}

fn changed(old: Vec<KnownHostKey>) -> Changed {
    Changed {
        pane: PaneId(3),
        host: HOST.to_owned(),
        sent: print(SENT),
        told_by: KeyToldBy::Handed,
        old,
        complete: true,
    }
}

fn open(cx: &mut TestAppContext) -> (Entity<KnownHostsPage>, &mut VisualTestContext, Events) {
    cx.update(known_hosts_page::init);
    let (page, cx) = cx.add_window_view(|_window, cx| KnownHostsPage::new(cx));
    let events = Events::default();
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&page, move |_, event: &KnownHostsEvent, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
    });
    cx.simulate_resize(size(px(WIDE), px(4000.)));
    (page, cx, events)
}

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

fn set_changed(page: &Entity<KnownHostsPage>, cx: &mut VisualTestContext, about: Changed) {
    page.update(cx, |page, cx| page.set_changed(Some(about), cx));
}

#[gpui::test]
fn the_old_entry_goes_only_with_the_end_of_the_new_fingerprint_typed(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    set_changed(&page, cx, changed(vec![key(true, 7, &[HOST])]));

    // Nothing typed: the page says so, and asks its owner for nothing.
    click(cx, "known-hosts-remove-0");
    assert!(page.read_with(cx, |page, _| page.says_mismatch()));
    assert!(shown(cx, "known-hosts-mismatch"));

    // Too little, the end of the old one, other letters: all the same.
    for wrong in ["3tD2s", "irWGayPY", "cvj3td2s"] {
        click(cx, "known-hosts-typed");
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input(wrong);
        assert!(!shown(cx, "known-hosts-mismatch"), "typing takes it back");
        click(cx, "known-hosts-remove-0");
        assert!(shown(cx, "known-hosts-mismatch"), "{wrong}");
    }
    assert_eq!(*events.borrow(), []);

    // The right end, and still Enter in the field sends nothing.
    click(cx, "known-hosts-typed");
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input(END);
    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), []);
    click(cx, "known-hosts-remove-0");
    assert_eq!(
        *events.borrow(),
        [KnownHostsEvent::RemoveRequested {
            pane: PaneId(3),
            line: 7,
            old: print(OLD),
            sent: print(SENT),
            typed: END.to_owned(),
        }]
    );
}

#[gpui::test]
fn another_new_key_empties_what_was_typed_for_the_one_before(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    set_changed(&page, cx, changed(vec![key(true, 7, &[HOST])]));
    click(cx, "known-hosts-typed");
    cx.simulate_input(END);

    let other = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAACvj3tD2s";
    set_changed(
        &page,
        cx,
        Changed {
            sent: print(other),
            ..changed(vec![key(true, 7, &[HOST])])
        },
    );
    click(cx, "known-hosts-remove-0");

    assert!(page.read_with(cx, |page, _| page.says_mismatch()));
    assert_eq!(*events.borrow(), []);
}

/// Finding P11: a fingerprint that only stands on the terminal is not shown
/// as one Mimir computed.
#[gpui::test]
fn the_page_says_where_the_new_fingerprint_comes_from(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    set_changed(&page, cx, changed(vec![key(true, 7, &[HOST])]));
    assert!(shown(cx, "known-hosts-sent-handed"));
    assert!(!shown(cx, "known-hosts-sent-by-terminal"));

    set_changed(
        &page,
        cx,
        Changed {
            told_by: KeyToldBy::Terminal,
            ..changed(vec![key(true, 7, &[HOST])])
        },
    );
    assert!(shown(cx, "known-hosts-sent-by-terminal"));
    assert!(!shown(cx, "known-hosts-sent-handed"));
}

#[gpui::test]
fn an_entry_of_another_file_is_never_removed_only_its_command_is_copied(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    set_changed(&page, cx, changed(vec![key(false, 12, &[HOST])]));

    assert!(!shown(cx, "known-hosts-remove-0"));
    assert!(
        !shown(cx, "known-hosts-typed"),
        "nothing of Mimir's to remove"
    );
    assert!(shown(cx, "known-hosts-command-0"));
    click(cx, "known-hosts-copy-0");

    assert_eq!(
        *events.borrow(),
        [KnownHostsEvent::CommandCopied(format!(
            "ssh-keygen -R '{HOST}' -f '{USERS}'"
        ))]
    );
}

#[gpui::test]
fn connecting_again_is_offered_only_once_no_old_entry_is_left(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    set_changed(&page, cx, changed(vec![key(false, 12, &[HOST])]));
    assert!(!shown(cx, "known-hosts-connect"));

    set_changed(
        &page,
        cx,
        Changed {
            complete: false,
            ..changed(Vec::new())
        },
    );
    assert!(shown(cx, "known-hosts-incomplete"), "said, not hidden");
    click(cx, "known-hosts-connect");
    assert_eq!(
        *events.borrow(),
        [KnownHostsEvent::ConnectRequested(PaneId(3))]
    );
}

/// Both fingerprints, the place and the actions fit at every width and at
/// the largest text; Mimir's own file stands apart from the others.
#[gpui::test]
fn everything_fits_in_a_narrow_and_a_wide_window(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    assert!(shown(cx, "known-hosts-reading"), "until the core answered");
    set_changed(
        &page,
        cx,
        changed(vec![key(true, 7, &[HOST]), key(false, 12, &[])]),
    );
    page.update(cx, |page, cx| {
        page.set_known(
            Known {
                own_file: Some(OWN.to_owned()),
                own_check: KnownHostsCheck::Differs,
                own_digest: Some("ab".repeat(32)),
                own: vec![key(true, 7, &[HOST, "build.example"])],
                other_lines: 2,
                others: vec![key(false, 12, &[])],
                unread: vec!["odd.example".to_owned()],
            },
            cx,
        )
    });
    for pixels in [14, 20] {
        let text = TextSize::from_pixels(pixels).expect("a step");
        cx.update(|window, _| theme::apply_text_size(text, window));
        for width in [NARROW, WIDE] {
            cx.simulate_resize(size(px(width), px(9000.)));
            for part in [
                "known-hosts-sent",
                "known-hosts-typed",
                "known-hosts-old-0",
                "known-hosts-remove-0",
                "known-hosts-old-1",
                "known-hosts-copy-1",
                "known-hosts-own-0",
                "known-hosts-other-lines",
                "known-hosts-own-differs",
                "known-hosts-own-confirm",
                "known-hosts-other-0",
                "known-hosts-unread",
            ] {
                let place = bounds(cx, part);
                assert!(
                    f32::from(place.right()) <= width && f32::from(place.left()) >= 0.,
                    "{part} at {width} with {pixels}: {place:?}"
                );
            }
            // The new one first, then the old ones, then the lists.
            let tops: Vec<f32> = [
                "known-hosts-sent",
                "known-hosts-old-0",
                "known-hosts-old-1",
                "known-hosts-own-0",
                "known-hosts-other-0",
            ]
            .iter()
            .map(|part| f32::from(bounds(cx, part).top()))
            .collect();
            assert!(tops.windows(2).all(|two| two[0] < two[1]), "{tops:?}");
        }
    }
}

/// Finding P8 of the fifth review: a file of Mimir's that is not as it was
/// sealed is said to be, and the user's word is one for what was shown.
/// Where the vault cannot tell there is nothing to confirm, and where all
/// is as sealed there is no word at all.
#[gpui::test]
fn mimirs_file_that_differs_is_said_and_confirmed_as_shown(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    let known = |own_check| Known {
        own_file: Some(OWN.to_owned()),
        own_check,
        own_digest: Some("ab".repeat(32)),
        own: vec![key(true, 7, &[HOST])],
        ..Known::default()
    };
    for (check, said, confirms) in [
        (KnownHostsCheck::AsSealed, false, false),
        (KnownHostsCheck::NotChecked, true, false),
        (KnownHostsCheck::NotSealed, true, true),
        (KnownHostsCheck::Differs, true, true),
    ] {
        page.update(cx, |page, cx| page.set_known(known(check), cx));
        cx.run_until_parked();
        assert_eq!(shown(cx, "known-hosts-own-differs"), said, "{check:?}");
        assert_eq!(shown(cx, "known-hosts-own-confirm"), confirms, "{check:?}");
    }
    click(cx, "known-hosts-own-confirm");
    assert_eq!(
        *events.borrow(),
        [KnownHostsEvent::ConfirmRequested("ab".repeat(32))]
    );
}

#[gpui::test]
fn the_page_can_be_used_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    set_changed(&page, cx, changed(vec![key(true, 7, &[HOST])]));
    cx.focus(&page);
    cx.run_until_parked();

    // From the way back: the field, then the action at the old entry.
    cx.simulate_keystrokes("tab");
    cx.simulate_input(END);
    cx.simulate_keystrokes("tab enter");
    assert_eq!(events.borrow().len(), 1);
    assert!(matches!(
        events.borrow()[0],
        KnownHostsEvent::RemoveRequested { line: 7, .. }
    ));
    cx.simulate_keystrokes("escape");
    assert_eq!(events.borrow().last(), Some(&KnownHostsEvent::Closed));
}

#[test]
fn a_command_is_quoted_for_a_shell_and_never_shows_other_than_it_copies() {
    assert_eq!(
        removal_command("h", "/home/o'neil/known_hosts").as_deref(),
        Some(r"ssh-keygen -R 'h' -f '/home/o'\''neil/known_hosts'")
    );
    // A name that hides something is no command.
    assert_eq!(removal_command("h\n; rm -rf ~", USERS), None);
    assert_eq!(removal_command("h", "/tmp/a\u{202e}b"), None);
    assert_eq!(removal_command("", USERS), None);
}

#[test]
fn a_key_says_whom_it_is_for_and_where_it_stands() {
    let plain = key(true, 7, &["a.example", "b\u{200b}.example"]);
    let names = names_text(&plain);
    assert!(names.contains("a.example"), "{names}");
    assert!(!names.contains('\u{200b}'), "data: {names}");
    assert_eq!(place_text(&plain), format!("{OWN}, line 7"));
    // A hashed line has no name; the host it was found for is said.
    let hashed = names_text(&key(false, 1, &[]));
    assert!(
        hashed.contains(HOST) && hashed.contains("hashed"),
        "{hashed}"
    );
}
