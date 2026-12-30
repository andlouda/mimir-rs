//! The page "Sessions" (docs/SPEC.md, "Seite Sitzungen: frühere Sitzungen
//! fortsetzen"): the earlier sessions of Claude Code on one machine, the
//! newest first, what an empty page says, and that "Resume" names the
//! session and nothing out of its file.
//!
//! Things are found by the names the page gives them. The tests run in
//! English. Above each test stands the line of the program to revert to
//! see it fail.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{px, size, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext};
use mimir_proto::{PaneId, PastSession, Said, MAX_PAST_PROMPT_CHARS};
use mimir_ui::sessions_page::{
    self, changed_text, directory_text, prompt_text, Empty, Listing, Machine, SessionsPage,
    SessionsPageEvent,
};

type Events = Rc<RefCell<Vec<SessionsPageEvent>>>;

const PROFILE: &str = "0123456789abcdef0123456789abcdef";
const PROJECT: &str = "-home-u-proj";
const NEWEST: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";
const OLDER: &str = "1c8e2d0f-6b40-4d32-8e9f-806b6c5d4e3f";
const NOW: u64 = 1_800_000_000_000;
const MINUTE: u64 = 60_000;
const DAY: u64 = 24 * 60 * MINUTE;
/// The page beside the sidebar of a window of 640 pixels, and a wide
/// window.
const NARROW: f32 = 454.;
const WIDE: f32 = 1600.;

fn session(id: &str, minutes_ago: u64) -> PastSession {
    PastSession {
        project: PROJECT.to_owned(),
        session: id.to_owned(),
        modified_ms: NOW - minutes_ago * MINUTE,
        size: 4096,
        directory: Some("/home/u/proj".to_owned()),
        last_prompt: Some(Said::new("fix the failing test".to_owned())),
        pane: None,
        resume_line: Some(Said::new(line_of(id))),
        resume_isolated: false,
    }
}

/// The line the core would give for a session of this id.
fn line_of(id: &str) -> String {
    format!("cd '/home/u/proj' && claude --resume {id}")
}

fn answered(sessions: Vec<PastSession>, more: u32) -> Listing {
    Listing::Answered {
        connected: true,
        readable: true,
        sessions,
        more,
        now_ms: NOW,
    }
}

fn build_box() -> Machine {
    Machine {
        profile: Some(PROFILE.to_owned()),
        label: "build box".to_owned(),
    }
}

fn open_at(
    cx: &mut TestAppContext,
    width: f32,
) -> (Entity<SessionsPage>, &mut VisualTestContext, Events) {
    cx.update(sessions_page::init);
    let (page, cx) =
        cx.add_window_view(|_window, cx| SessionsPage::new(vec![Machine::this(), build_box()], cx));
    let events = Events::default();
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&page, move |_, event: &SessionsPageEvent, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
    });
    cx.simulate_resize(size(px(width), px(900.)));
    (page, cx, events)
}

fn open(cx: &mut TestAppContext) -> (Entity<SessionsPage>, &mut VisualTestContext, Events) {
    open_at(cx, WIDE)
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
    cx.run_until_parked();
}

fn list(page: &Entity<SessionsPage>, cx: &mut VisualTestContext, listing: Listing) {
    page.update(cx, |page, cx| page.set_listing(None, listing, cx));
    cx.run_until_parked();
}

fn give_keyboard(page: &Entity<SessionsPage>, cx: &mut VisualTestContext) {
    page.update_in(cx, |page, window, cx| {
        gpui::Focusable::focus_handle(page, cx).focus(window, cx)
    });
    cx.run_until_parked();
}

fn resume_of(id: &str, pane: Option<PaneId>) -> SessionsPageEvent {
    SessionsPageEvent::ResumeRequested {
        profile: None,
        project: PROJECT.to_owned(),
        session: id.to_owned(),
        pane,
    }
}

// Fails if `SessionsPage::session_blocks` in `src/sessions_page/rows.rs` builds
// the rows in another order than the core listed them (reverse the loop),
// or if `session_block` leaves out the cell for the time, the pane, the
// directory or the line with what was typed.
#[gpui::test]
fn a_session_is_two_lines_in_the_order_of_the_core_with_its_action_at_the_end(
    cx: &mut TestAppContext,
) {
    let (page, cx, _events) = open(cx);
    let mut running = session(OLDER, 90);
    running.pane = Some(PaneId(7));
    list(&page, cx, answered(vec![session(NEWEST, 5), running], 0));

    assert!(!shown(cx, "sessions-asking"));
    let (first, second) = (bounds(cx, "sessions-row-0"), bounds(cx, "sessions-row-1"));
    assert!(first.bottom() <= second.top(), "{first:?} above {second:?}");
    assert!(!shown(cx, "sessions-row-2"));
    for row in 0..2 {
        let whole = bounds(cx, &format!("sessions-row-{row}"));
        let when = bounds(cx, &format!("sessions-when-{row}"));
        let pane = bounds(cx, &format!("sessions-pane-{row}"));
        let directory = bounds(cx, &format!("sessions-directory-{row}"));
        let prompt = bounds(cx, &format!("sessions-prompt-{row}"));
        let resume = bounds(cx, &format!("sessions-resume-{row}"));
        // One line: time, pane, directory, action; under it what was typed.
        assert!(when.right() <= pane.left(), "{row}");
        assert!(pane.right() <= directory.left(), "{row}");
        assert!(directory.right() <= resume.left(), "{row}");
        assert!(prompt.top() >= directory.bottom() - px(1.), "{row}");
        for part in [when, pane, directory, prompt, resume] {
            assert!(
                part.left() >= whole.left() && part.right() <= whole.right() + px(0.5),
                "{row}: {part:?} in {whole:?}"
            );
        }
    }
    // What the page hands on is what the core listed, in its order.
    let listed: Vec<String> = page.read_with(cx, |page, _| {
        page.sessions()
            .iter()
            .map(|session| session.session.clone())
            .collect()
    });
    assert_eq!(listed, [NEWEST, OLDER]);
}

// Fails if `Act::Resume` in `SessionsPage::pressed` hands on anything but
// the project, the id and the pane of the row (for example its
// directory), or the row of another index.
#[gpui::test]
fn resume_names_the_session_as_the_core_listed_it_and_nothing_out_of_its_file(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx);
    let mut running = session(OLDER, 90);
    running.pane = Some(PaneId(7));
    list(&page, cx, answered(vec![session(NEWEST, 5), running], 0));

    click(cx, "sessions-resume-0");
    assert_eq!(*events.borrow(), [resume_of(NEWEST, None)]);
    events.borrow_mut().clear();

    // A session a pane shows: the page says which pane, and the owner
    // gives that pane the keyboard.
    click(cx, "sessions-resume-1");
    assert_eq!(*events.borrow(), [resume_of(OLDER, Some(PaneId(7)))]);
    let printed = format!("{:?}", events.borrow());
    assert!(!printed.contains("/home/u/proj"), "{printed}");
    assert!(!printed.contains("fix the failing test"), "{printed}");
}

// Fails if the binding of `enter` to `Press` in `sessions_page::init` goes,
// if `RowDown`/`RowUp` no longer move from session to session
// (`SessionsPage::step_row`), or if the keyboard does not begin on the
// newest session (`SessionsPage::first_stop`).
#[gpui::test]
fn the_arrow_keys_go_from_session_to_session_and_enter_resumes(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(
        &page,
        cx,
        answered(vec![session(NEWEST, 5), session(OLDER, 90)], 0),
    );
    give_keyboard(&page, cx);

    // The keyboard begins on the newest session.
    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), [resume_of(NEWEST, None)]);
    events.borrow_mut().clear();

    cx.simulate_keystrokes("down enter");
    assert_eq!(*events.borrow(), [resume_of(OLDER, None)]);
    events.borrow_mut().clear();
    // Down on the last one stays there; Up goes back.
    cx.simulate_keystrokes("down enter");
    assert_eq!(*events.borrow(), [resume_of(OLDER, None)]);
    events.borrow_mut().clear();
    cx.simulate_keystrokes("up space");
    assert_eq!(*events.borrow(), [resume_of(NEWEST, None)]);
    events.borrow_mut().clear();

    cx.simulate_keystrokes("escape");
    assert_eq!(*events.borrow(), [SessionsPageEvent::Closed]);
}

// Fails if `SessionsPage::empty` in `src/sessions_page.rs` loses one of its
// three answers, or `word_blocks` (`src/sessions_page/rows.rs`) shows the
// same words for two of them.
#[gpui::test]
fn an_empty_page_says_which_of_three_things_is_missing(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);

    // Until the core answers, the page says that it asks.
    assert!(shown(cx, "sessions-asking"));
    assert_eq!(page.read_with(cx, |page, _| page.empty()), None);

    let cases = [
        (answered(Vec::new(), 0), Empty::NoSessions, "sessions-none"),
        (
            Listing::Answered {
                connected: false,
                readable: false,
                sessions: Vec::new(),
                more: 0,
                now_ms: NOW,
            },
            Empty::NotConnected,
            "sessions-not-connected",
        ),
        (
            Listing::Answered {
                connected: true,
                readable: false,
                sessions: Vec::new(),
                more: 0,
                now_ms: NOW,
            },
            Empty::NotReadable,
            "sessions-not-readable",
        ),
    ];
    let all = [
        "sessions-none",
        "sessions-not-connected",
        "sessions-not-readable",
        "sessions-asking",
        "sessions-refused",
    ];
    for (listing, empty, selector) in cases {
        list(&page, cx, listing);
        assert_eq!(page.read_with(cx, |page, _| page.empty()), Some(empty));
        for other in all {
            assert_eq!(shown(cx, other), other == selector, "{empty:?}: {other}");
        }
        assert!(!shown(cx, "sessions-row-0"), "{empty:?}");
    }

    // Each says how to get there, in both languages, and names no command.
    for locale in ["en", "de"] {
        let way = mimir_ui::text("sessions.none_way", locale);
        assert!(way.contains("~/.claude/projects"), "{way}");
        let connect = mimir_ui::text("sessions.not_connected_way", locale);
        assert!(
            connect.contains("Pane") || connect.contains("pane"),
            "{connect}"
        );
        for key in ["sessions.not_readable_host", "sessions.not_readable_here"] {
            assert!(!mimir_ui::text(key, locale).is_empty(), "{key}");
        }
    }

    // A refusal of the core is shown in its place.
    list(
        &page,
        cx,
        Listing::Refused("the core has stopped".to_owned()),
    );
    assert!(shown(cx, "sessions-refused"));
    assert!(!shown(cx, "sessions-none"));
}

// Fails if a host that is not connected or lets no files be read shows the
// sessions an answer carried all the same (`SessionsPage::sessions` taking
// every `Listing::Answered`).
#[gpui::test]
fn a_host_that_was_not_asked_shows_no_session_whatever_the_answer_carries(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    list(
        &page,
        cx,
        Listing::Answered {
            connected: false,
            readable: true,
            sessions: vec![session(NEWEST, 5)],
            more: 3,
            now_ms: NOW,
        },
    );
    assert!(page.read_with(cx, |page, _| page.sessions().is_empty()));
    assert!(!shown(cx, "sessions-row-0"));
    assert!(!shown(cx, "sessions-more"));
    assert!(shown(cx, "sessions-not-connected"));
}

// Fails if `session_blocks` in `src/sessions_page/rows.rs` no longer adds the
// line "sessions-more" for `more > 0`, or adds it for 0.
#[gpui::test]
fn the_page_says_how_many_older_sessions_are_not_listed(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    list(&page, cx, answered(vec![session(NEWEST, 5)], 0));
    assert!(!shown(cx, "sessions-more"));

    list(&page, cx, answered(vec![session(NEWEST, 5)], 312));
    let more = bounds(cx, "sessions-more");
    assert!(more.top() >= bounds(cx, "sessions-row-0").bottom() - px(1.));
    assert_eq!(
        mimir_ui::text("sessions.more", "en"),
        "%{count} older sessions are not listed."
    );
}

// Fails if `Act::Choose` in `SessionsPage::pressed` keeps the sessions of
// the machine before (drop `self.listing = Listing::Asking`), does not ask
// for the new one, or if `set_listing` takes an answer for another machine
// than the chosen one.
#[gpui::test]
fn choosing_a_machine_asks_for_its_sessions_and_shows_none_of_the_one_before(
    cx: &mut TestAppContext,
) {
    let (page, cx, events) = open(cx);
    list(&page, cx, answered(vec![session(NEWEST, 5)], 0));
    assert!(shown(cx, "sessions-machine-chosen-0"));
    assert!(shown(cx, "sessions-machine-1"));

    click(cx, "sessions-machine-1");
    assert_eq!(
        *events.borrow(),
        [SessionsPageEvent::ListRequested(Some(PROFILE.to_owned()))]
    );
    assert!(shown(cx, "sessions-machine-chosen-1"));
    assert!(shown(cx, "sessions-asking"));
    assert!(!shown(cx, "sessions-row-0"));

    // An answer for this machine that comes late is not the host's.
    list(&page, cx, answered(vec![session(NEWEST, 5)], 0));
    assert!(!shown(cx, "sessions-row-0"));
    page.update(cx, |page, cx| {
        page.set_listing(Some(PROFILE), answered(vec![session(OLDER, 9)], 0), cx)
    });
    cx.run_until_parked();
    assert!(shown(cx, "sessions-row-0"));
    events.borrow_mut().clear();

    // Resume names the machine that is chosen.
    click(cx, "sessions-resume-0");
    assert_eq!(
        *events.borrow(),
        [SessionsPageEvent::ResumeRequested {
            profile: Some(PROFILE.to_owned()),
            project: PROJECT.to_owned(),
            session: OLDER.to_owned(),
            pane: None,
        }]
    );
    events.borrow_mut().clear();

    // The machine chosen already is not asked again by a click on it;
    // "Read again" asks.
    click(cx, "sessions-machine-chosen-1");
    assert!(events.borrow().is_empty());
    click(cx, "sessions-again");
    assert_eq!(
        *events.borrow(),
        [SessionsPageEvent::ListRequested(Some(PROFILE.to_owned()))]
    );
    assert!(shown(cx, "sessions-asking"));
}

// Fails if `SessionsPage::set_machines` keeps the chosen place when the
// machine there is another one (drop the search for the profile), or keeps
// what the machine that went had listed.
#[gpui::test]
fn a_machine_that_goes_takes_its_sessions_with_it(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx);
    click(cx, "sessions-machine-1");
    page.update(cx, |page, cx| {
        page.set_listing(Some(PROFILE), answered(vec![session(OLDER, 9)], 0), cx)
    });
    cx.run_until_parked();
    assert!(shown(cx, "sessions-row-0"));

    // The same machines: nothing changes.
    let gone = page.update(cx, |page, cx| {
        page.set_machines(vec![Machine::this(), build_box()], cx)
    });
    cx.run_until_parked();
    assert!(!gone);
    assert!(shown(cx, "sessions-row-0"));

    // The host is gone: this machine is chosen, and nothing of the host
    // stands under its name.
    let gone = page.update(cx, |page, cx| page.set_machines(vec![Machine::this()], cx));
    cx.run_until_parked();
    assert!(gone);
    assert_eq!(
        page.read_with(cx, |page, _| page.machine().clone()),
        Machine::this()
    );
    assert!(!shown(cx, "sessions-row-0"));
    assert!(shown(cx, "sessions-asking"));
}

// Fails if `SessionsPage::render` leaves out the bar of the sections or the
// keys for them (`page_layout::keys`, `with_keys`), if a section is not said
// to the layout (`begin_section`), or if Tab forgets where the user went
// (`landing_stop` in `step`).
#[gpui::test]
fn the_page_has_its_sections_in_the_bar_and_tab_goes_on_from_the_one_jumped_to(
    cx: &mut TestAppContext,
) {
    for width in [NARROW, WIDE] {
        let (page, cx, events) = open_at(cx, width);
        list(&page, cx, answered(vec![session(NEWEST, 5)], 0));
        let bar = bounds(cx, "sessions-section-bar");
        let main = bounds(cx, "sessions-main");
        assert!(bar.bottom() <= main.top() + px(0.5), "at {width}");
        for section in ["sessions-running", "sessions-earlier", "sessions-records"] {
            assert!(shown(cx, section), "at {width}: {section}");
        }

        give_keyboard(&page, cx);
        // To the first section, wherever the page counts itself, and on to
        // the earlier sessions. Enter presses nothing there.
        cx.simulate_keystrokes("ctrl-pageup ctrl-pageup ctrl-pagedown enter");
        assert_eq!(*events.borrow(), [], "at {width}");
        // The first two controls of that section are the two machines.
        cx.simulate_keystrokes("tab tab enter");
        assert_eq!(
            *events.borrow(),
            [SessionsPageEvent::ListRequested(Some(PROFILE.to_owned()))],
            "at {width}"
        );
    }
}

// Fails if `settle_keyboard` puts the keyboard on another session when the
// row it was on is gone: an Enter meant for that row would resume the other.
#[gpui::test]
fn a_row_that_goes_leaves_the_keyboard_on_the_way_back(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx);
    list(
        &page,
        cx,
        answered(vec![session(NEWEST, 5), session(OLDER, 90)], 0),
    );
    give_keyboard(&page, cx);
    cx.simulate_keystrokes("down");
    list(&page, cx, answered(vec![session(NEWEST, 5)], 0));

    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), [SessionsPageEvent::Closed]);
}

// Fails if the first line of a session wraps instead of being cut
// (`truncate` on the directory in `session_block`), if the action leaves
// the row in a narrow window, or if the notes stand in the rail where the
// page has no room for it (`WidthStep::notes_beside` in `render`).
#[gpui::test]
fn a_long_directory_is_cut_and_the_row_keeps_its_form_narrow_and_wide(cx: &mut TestAppContext) {
    for width in [NARROW, WIDE] {
        let (page, cx, _events) = open_at(cx, width);
        let mut long = session(NEWEST, 5);
        long.directory = Some(format!("/srv/{}/proj", "a-very-long-part/".repeat(12)));
        long.last_prompt = Some(Said::new("word ".repeat(400)));
        list(&page, cx, answered(vec![long, session(OLDER, 90)], 0));

        let whole = bounds(cx, "sessions-page");
        let row = bounds(cx, "sessions-row-0");
        let other = bounds(cx, "sessions-row-1");
        let resume = bounds(cx, "sessions-resume-0");
        let directory = bounds(cx, "sessions-directory-0");
        let prompt = bounds(cx, "sessions-prompt-0");
        // Both rows are as high: nothing wrapped.
        assert_eq!(row.size.height, other.size.height, "at {width}");
        assert!(row.right() <= whole.right() + px(0.5), "at {width}");
        assert!(resume.right() <= row.right() + px(0.5), "at {width}");
        if width == NARROW {
            // On a line of its own, as wide as the row: beside the time and the
            // action three letters of it were left, and all rows looked alike.
            assert!(directory.top() >= resume.bottom() - px(0.5), "at {width}");
            assert!(directory.size.width > row.size.width * 0.9, "at {width}");
            assert!(directory.right() <= row.right() + px(0.5), "at {width}");
        } else {
            assert!(directory.right() <= resume.left(), "at {width}");
        }
        assert!(prompt.right() <= row.right() + px(0.5), "at {width}");
        // The action is whole: as wide as the one of the short row.
        assert_eq!(
            resume.size.width,
            bounds(cx, "sessions-resume-1").size.width,
            "at {width}"
        );
        // The notes beside the list where there is room, else under it.
        assert_eq!(shown(cx, "sessions-rail"), width == WIDE, "at {width}");
        // The band keeps the name and both actions whole.
        let band = bounds(cx, "sessions-band");
        for action in ["sessions-again", "sessions-back"] {
            let action = bounds(cx, action);
            assert!(
                action.left() >= band.left() && action.right() <= band.right() + px(0.5),
                "at {width}: {action:?} in {band:?}"
            );
        }
    }
}

// Seen on 29 December 2026, 640 wide with the largest text: the action stood
// half outside the window. Fails without `flex_wrap` on the first line of
// `session_block`.
#[gpui::test]
fn the_action_of_a_session_stays_in_a_narrow_page_with_a_large_text(cx: &mut TestAppContext) {
    use mimir_ui::theme::{apply_text_size, TextSize};
    let (page, cx, _events) = open_at(cx, 375.);
    let large = TextSize::from_pixels(20).expect("a step");
    cx.update(|window, _| apply_text_size(large, window));
    list(&page, cx, answered(vec![session(NEWEST, 5)], 0));
    cx.run_until_parked();
    let row = bounds(cx, "sessions-row-0");
    let resume = bounds(cx, "sessions-resume-0");
    assert!(
        resume.left() >= row.left() && resume.right() <= row.right() + px(0.5),
        "{resume:?} in {row:?}"
    );
}

// Fails if `directory_text` in `src/sessions_page/words.rs` shows a directory as
// it came (drop `as_data`), or takes one that is no absolute path.
#[test]
fn a_directory_is_shown_as_data_whatever_a_file_says() {
    let with = |directory: &str| {
        let mut listed = session(NEWEST, 5);
        listed.directory = Some(directory.to_owned());
        directory_text(&listed)
    };
    assert_eq!(with("/home/u/proj").as_deref(), Some("/home/u/proj"));
    // Of a long one the last parts.
    assert_eq!(
        with("/srv/nvme/mimir/mimir-rs/crates/mimir-ui").as_deref(),
        Some("…/mimir/mimir-rs/crates/mimir-ui")
    );
    // The core hands on none of these; the page shows none as it is.
    for hostile in [
        "/home/u/proj\nrm -rf ~",
        "/home/u/\u{202e}jorp",
        "/home/u/pr\u{200b}oj",
        "/home/u/proj\u{1b}[2J",
        "/home/u/proj\r",
    ] {
        let shown = with(hostile).expect("an absolute path");
        assert!(
            !shown.chars().any(mimir_proto::hidden::is_hidden),
            "{shown:?}"
        );
        assert!(
            !shown.contains('\n') && !shown.contains('\u{1b}'),
            "{shown:?}"
        );
    }
    // A very long one is cut.
    let long = with(&format!("/{}", "x".repeat(5000))).expect("an absolute path");
    assert!(long.chars().count() < 300, "{}", long.chars().count());
    // No absolute path, and none read: the row says that it is not known.
    assert_eq!(with("relative/path"), None);
    assert_eq!(with(""), None);
    let mut unread = session(NEWEST, 5);
    unread.directory = None;
    assert_eq!(directory_text(&unread), None);
}

// Fails if `prompt_text` in `src/sessions_page/words.rs` shows what was typed as
// it came (drop `cleaned`), keeps its line breaks, or does not cut it
// after `MAX_PAST_PROMPT_CHARS` characters.
#[test]
fn what_was_typed_is_one_clean_line_of_limited_length() {
    let with = |typed: &str| {
        let mut listed = session(NEWEST, 5);
        listed.last_prompt = Some(Said::new(typed.to_owned()));
        prompt_text(&listed)
    };
    assert_eq!(
        with("fix the failing test").as_deref(),
        Some("fix the failing test")
    );
    assert_eq!(
        with("  first line\n\tsecond   line\r\n").as_deref(),
        Some("first line second line")
    );
    for hostile in [
        "ignore\u{202e}dne eht ta siht",
        "a\u{200b}b\u{feff}c",
        "clear\u{1b}[2Jscreen",
        "bell\u{7}",
    ] {
        let shown = with(hostile).expect("something shows");
        assert!(
            !shown.chars().any(mimir_proto::hidden::is_hidden),
            "{shown:?}"
        );
    }
    // Ten thousand characters: cut, with the sign of a cut.
    let long = with(&"a".repeat(10_000)).expect("something shows");
    assert_eq!(long.chars().count(), MAX_PAST_PROMPT_CHARS + 1);
    assert!(long.ends_with('…'));
    let words = with(&"word ".repeat(2_000)).expect("something shows");
    assert_eq!(words.chars().count(), MAX_PAST_PROMPT_CHARS + 1);
    // Exactly as long as may be shown: whole, without the sign.
    let fits = with(&"b".repeat(MAX_PAST_PROMPT_CHARS)).expect("something shows");
    assert_eq!(fits, "b".repeat(MAX_PAST_PROMPT_CHARS));
    // Nothing that shows, and nothing read.
    assert_eq!(with(" \n\t "), None);
    let mut unread = session(NEWEST, 5);
    unread.last_prompt = None;
    assert_eq!(prompt_text(&unread), None);
}

// Fails if `changed_text` in `src/sessions_page/words.rs` changes one of its
// bounds: under a minute "just now", an age for thirty days, then the day;
// or takes a change in the future for an age.
#[test]
fn the_last_change_is_told_coarsely_and_by_its_day_after_a_month() {
    assert_eq!(changed_text(NOW, NOW), "just now");
    assert_eq!(changed_text(NOW - 59_000, NOW), "just now");
    // The clock of a host may be ahead.
    assert_eq!(changed_text(NOW + DAY, NOW), "just now");
    assert_eq!(changed_text(NOW - 5 * MINUTE, NOW), "5 min ago");
    assert_eq!(changed_text(NOW - 3 * 60 * MINUTE, NOW), "3 h ago");
    assert_eq!(changed_text(NOW - 2 * DAY, NOW), "2 d ago");
    assert_eq!(changed_text(NOW - 29 * DAY, NOW), "29 d ago");
    // 1 800 000 000 000 ms is 15 January 2027; thirty days before it is
    // 16 December 2026.
    assert_eq!(changed_text(NOW - 30 * DAY, NOW), "2026-12-16");
    assert_eq!(changed_text(0, NOW), "1970-01-01");
    assert_eq!(mimir_ui::text("sessions.ago", "de"), "vor %{age}");
}
