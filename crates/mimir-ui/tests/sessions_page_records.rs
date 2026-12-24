//! The third section of the page "Sessions" and what a row says before it
//! is resumed (`docs/SPEC.md`, "Seite Sitzungen", "Isolierte Panes";
//! findings R3-M2 and R3-M4 of the review of 25 December 2026): the records
//! that panes run or ran isolated are listed, also when nothing else can be
//! told; every reason why the marks are unknown has its own words; and a
//! session that ran isolated says that its pane opens isolated.
//!
//! Things are found by the names the page gives them. The tests run in
//! English. Above each test stands the line of the program to revert to
//! see it fail.

use gpui::{px, size, Bounds, Entity, Pixels, TestAppContext, VisualContext, VisualTestContext};
use mimir_proto::{MarksUnknown, PaneId, PastSession, Said};
use mimir_ui::sessions_page::{self, Listing, Machine, RecordLine, Records, SessionsPage};

const PROJECT: &str = "-home-u-proj";
const ID: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";
const NOW: u64 = 1_800_000_000_000;
const LINE: &str = "cd '/home/u/my  proj' && claude --resume 0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";
const HOUR: u64 = 3_600_000;

fn session(line: Option<&str>, ran_isolated: bool) -> PastSession {
    PastSession {
        project: PROJECT.to_owned(),
        session: ID.to_owned(),
        modified_ms: NOW - HOUR,
        size: 4096,
        directory: line.map(|_| "/home/u/my  proj".to_owned()),
        last_prompt: None,
        pane: None,
        resume_line: line.map(|line| Said::new(line.to_owned())),
        ran_isolated,
    }
}

fn answered(sessions: Vec<PastSession>, why: Option<MarksUnknown>) -> Listing {
    Listing::Answered {
        connected: true,
        readable: true,
        sessions,
        more: 0,
        now_ms: NOW,
        marks_unknown: why.is_some(),
        marks_why: why,
    }
}

fn open(cx: &mut TestAppContext) -> (Entity<SessionsPage>, &mut VisualTestContext) {
    cx.update(sessions_page::init);
    let (page, cx) =
        cx.add_window_view(|_window, cx| SessionsPage::new(vec![Machine::this()], cx));
    cx.simulate_resize(size(px(1600.), px(900.)));
    cx.run_until_parked();
    (page, cx)
}

fn bounds_if_any(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    // `debug_bounds` wants a name that lives as long as the program.
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(selector)
}

fn shown(cx: &mut VisualTestContext, selector: &str) -> bool {
    bounds_if_any(cx, selector).is_some()
}

fn record(pane: u64, machine: Option<&str>, until: Option<u64>) -> RecordLine {
    RecordLine {
        pane: PaneId(pane),
        machine: machine.map(str::to_owned),
        since_ms: NOW - 3 * HOUR,
        until_ms: until,
        lifted_ms: None,
        sealed: true,
    }
}

// R3-M4. Fails if `record_blocks` in `src/sessions_page/records.rs` is not
// built by the page (drop the call in `render`), builds no line for a
// record, or stays silent while the core is asked or has none.
#[gpui::test]
fn the_panes_that_run_or_ran_isolated_are_listed_whatever_else_is_known(cx: &mut TestAppContext) {
    let (page, cx) = open(cx);
    // Before any answer: the section is there and says that it asks.
    assert!(shown(cx, "sessions-records"));
    assert!(shown(cx, "sessions-records-asking"));

    let none = Records::Answered {
        lines: Vec::new(),
        more: false,
        now_ms: NOW,
    };
    page.update(cx, |page, cx| page.set_records(none, cx));
    cx.run_until_parked();
    assert!(shown(cx, "sessions-records-none"));
    assert!(!shown(cx, "sessions-records-asking"));

    // Two records, with the vault locked and no session to show: the
    // section does not hang on either.
    let records = Records::Answered {
        lines: vec![
            record(7, None, None),
            record(4, Some("build box"), Some(NOW - HOUR)),
        ],
        more: true,
        now_ms: NOW,
    };
    page.update(cx, |page, cx| {
        page.set_listing(None, answered(Vec::new(), Some(MarksUnknown::VaultLocked)), cx);
        page.set_records(records.clone(), cx);
    });
    cx.run_until_parked();
    assert_eq!(page.read_with(cx, |page, _| page.records().clone()), records);
    assert!(shown(cx, "sessions-record-0"));
    assert!(shown(cx, "sessions-record-1"));
    assert!(!shown(cx, "sessions-record-2"));
    assert!(shown(cx, "sessions-records-more"));
    assert!(!shown(cx, "sessions-records-none"));
    // It only documents: the section has no action.
    assert!(shown(cx, "sessions-records-what"));

    page.update(cx, |page, cx| {
        page.set_records(Records::Refused("the store cannot be read".to_owned()), cx)
    });
    cx.run_until_parked();
    assert!(shown(cx, "sessions-records-refused"));
    assert!(!shown(cx, "sessions-record-0"));
}

// R3-M4. Fails if a reason has no words of its own in both languages
// (`marks_unknown_words` in `src/sessions_page/rows.rs` and the locale
// files), or if two reasons share their words.
#[test]
fn every_reason_why_the_marks_are_unknown_has_its_own_words_and_its_way_on() {
    let keys = [
        ("sessions.marks_no_vault", "page Vault", "Seite Tresor"),
        ("sessions.marks_locked", "Unlock", "Entsperre"),
        ("sessions.marks_not_taken_over", "Take it over", "Übernimm"),
        ("sessions.marks_owed", "Unlock", "Entsperre"),
        ("sessions.marks_full", "Lift marks", "Hebe Vermerke auf"),
        ("sessions.marks_damaged", "cannot be read", "nicht lesbar"),
    ];
    let mut seen = std::collections::BTreeSet::new();
    for (key, english, german) in keys {
        let en = mimir_ui::text(key, "en");
        let de = mimir_ui::text(key, "de");
        assert!(en.contains(english), "{key}: {en}");
        assert!(de.contains(german), "{key}: {de}");
        // What it means until then stands in every one of them.
        assert!(en.contains("isolated") && en.contains("AI clients"), "{key}: {en}");
        assert!(seen.insert(en), "{key} says what another reason says");
    }
}

// R3-M4. Fails if the page shows the words of one reason for another
// (`marks_unknown_words`), or none.
#[gpui::test]
fn the_page_says_why_it_cannot_tell_the_marks(cx: &mut TestAppContext) {
    let (page, cx) = open(cx);
    for why in [
        MarksUnknown::NoVault,
        MarksUnknown::VaultLocked,
        MarksUnknown::NotTakenOver,
        MarksUnknown::Owed,
        MarksUnknown::Full,
        MarksUnknown::Damaged,
    ] {
        page.update(cx, |page, cx| {
            page.set_listing(None, answered(vec![session(Some(LINE), false)], Some(why)), cx)
        });
        cx.run_until_parked();
        assert!(page.read_with(cx, |page, _| page.marks_unknown()), "{why:?}");
        assert!(shown(cx, "sessions-marks-unknown"), "{why:?}");
        // The page keeps working.
        assert!(shown(cx, "sessions-resume-0"), "{why:?}");
    }
}

// R3-M1, R3-M2. Fails if `SessionsPage::resume_terms` in
// `src/sessions_page/records.rs` cleans or cuts the line (it has to be the
// text the core gave), says "not isolated" for a session that ran
// isolated or while the marks are unknown, or assumes anything for a
// session that is not on the page.
#[gpui::test]
fn what_a_resume_carries_is_the_line_as_the_core_gave_it_and_whether_it_opens_isolated(
    cx: &mut TestAppContext,
) {
    let (page, cx) = open(cx);
    let terms = |page: &Entity<SessionsPage>, cx: &mut VisualTestContext| {
        page.read_with(cx, |page, _| page.resume_terms(PROJECT, ID))
    };

    page.update(cx, |page, cx| {
        page.set_listing(None, answered(vec![session(Some(LINE), false)], None), cx)
    });
    cx.run_until_parked();
    // Two blanks in a row and the quotes stay as they are.
    assert_eq!(terms(&page, cx), (Some(LINE.to_owned()), false));

    page.update(cx, |page, cx| {
        page.set_listing(None, answered(vec![session(Some(LINE), true)], None), cx)
    });
    assert_eq!(terms(&page, cx), (Some(LINE.to_owned()), true));

    page.update(cx, |page, cx| {
        let unknown = answered(vec![session(None, false)], Some(MarksUnknown::Owed));
        page.set_listing(None, unknown, cx)
    });
    assert_eq!(terms(&page, cx), (None, true));

    // Not on the page: no line, and isolated.
    assert_eq!(
        page.read_with(cx, |page, _| page.resume_terms(PROJECT, "another-session-id")),
        (None, true)
    );
}

// R3-M2. Fails if the action of a row that will open isolated says the
// same as any other (`opens_isolated` not asked in `session_block` of
// `src/sessions_page/rows.rs`), or if the two labels are the same words.
#[gpui::test]
fn a_row_whose_pane_opens_isolated_says_so_before_the_click(cx: &mut TestAppContext) {
    for locale in ["en", "de"] {
        assert_ne!(
            mimir_ui::text("sessions.resume", locale),
            mimir_ui::text("sessions.resume_isolated", locale)
        );
    }
    let (page, cx) = open(cx);
    let width = |cx: &mut VisualTestContext| {
        bounds_if_any(cx, "sessions-resume-0")
            .expect("the action of the row")
            .size
            .width
    };
    page.update(cx, |page, cx| {
        page.set_listing(None, answered(vec![session(Some(LINE), false)], None), cx)
    });
    cx.run_until_parked();
    let plain = width(cx);

    page.update(cx, |page, cx| {
        page.set_listing(None, answered(vec![session(Some(LINE), true)], None), cx)
    });
    cx.run_until_parked();
    // The longer words take more room: the action says more than before.
    assert!(width(cx) > plain);
}
