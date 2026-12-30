//! The third section of the page "Sessions" and what a row says before it
//! is resumed (`docs/SPEC.md`, "Seite Sitzungen", "Isolierte Panes" and
//! "Fortsetzen, isoliert"): the records that panes run or ran isolated are
//! listed as documentation, the section says when they cannot be kept, and
//! a session whose pane the core wants isolated says so before the click.
//! Nothing on the page asks for a vault.
//!
//! Things are found by the names the page gives them. The tests run in
//! English. Above each test stands the line of the program to revert to
//! see it fail.

use gpui::{px, size, Bounds, Entity, Pixels, TestAppContext, VisualTestContext};
use mimir_proto::{IsolatedBy, IsolationEnd, PaneId, PastSession, Said};
use mimir_ui::sessions_page::{self, Listing, Machine, RecordLine, Records, SessionsPage};

const PROJECT: &str = "-home-u-proj";
const ID: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";
const NOW: u64 = 1_800_000_000_000;
const LINE: &str = "cd '/home/u/my  proj' && claude --resume 0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";
const HOUR: u64 = 3_600_000;

fn session(line: Option<&str>, resume_isolated: bool) -> PastSession {
    PastSession {
        project: PROJECT.to_owned(),
        session: ID.to_owned(),
        modified_ms: NOW - HOUR,
        size: 4096,
        directory: line.map(|_| "/home/u/my  proj".to_owned()),
        last_prompt: None,
        pane: None,
        resume_line: line.map(|line| Said::new(line.to_owned())),
        resume_isolated,
    }
}

fn answered(sessions: Vec<PastSession>) -> Listing {
    Listing::Answered {
        connected: true,
        readable: true,
        sessions,
        more: 0,
        now_ms: NOW,
    }
}

fn open(cx: &mut TestAppContext) -> (Entity<SessionsPage>, &mut VisualTestContext) {
    cx.update(sessions_page::init);
    let (page, cx) = cx.add_window_view(|_window, cx| SessionsPage::new(vec![Machine::this()], cx));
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
        open: until.is_none(),
        by: IsolatedBy::User,
        ended: until.map(|_| IsolationEnd::Lifted),
    }
}

fn records(lines: Vec<RecordLine>, more: bool, usable: bool) -> Records {
    Records::Answered {
        lines,
        more,
        now_ms: NOW,
        usable,
        known_since_ms: None,
        unsealed: false,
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

    page.update(cx, |page, cx| {
        page.set_records(records(Vec::new(), false, true), cx)
    });
    cx.run_until_parked();
    assert!(shown(cx, "sessions-records-none"));
    assert!(!shown(cx, "sessions-records-asking"));
    assert!(!shown(cx, "sessions-records-unusable"));

    // Two records and no session to show: the section hangs on nothing
    // else the page knows.
    let two = records(
        vec![
            record(7, None, None),
            record(4, Some("build box"), Some(NOW - HOUR)),
        ],
        true,
        true,
    );
    page.update(cx, |page, cx| {
        page.set_listing(None, answered(Vec::new()), cx);
        page.set_records(two.clone(), cx);
    });
    cx.run_until_parked();
    assert_eq!(page.read_with(cx, |page, _| page.records().clone()), two);
    assert!(shown(cx, "sessions-record-0") && shown(cx, "sessions-record-how-0"));
    assert!(shown(cx, "sessions-record-1") && shown(cx, "sessions-record-how-1"));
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

// Fails if `record_blocks` no longer says first that the records cannot be
// kept (drop the block `sessions-records-unusable`), says it while they
// can, or if `SessionsPage::records_unusable` takes "not answered yet" or a
// refusal for "cannot": only the core's own word counts.
#[gpui::test]
fn the_section_says_when_the_records_cannot_be_kept_and_only_then(cx: &mut TestAppContext) {
    let (page, cx) = open(cx);
    let unusable = |page: &Entity<SessionsPage>, cx: &mut VisualTestContext| {
        page.read_with(cx, |page, _| page.records_unusable())
    };
    // Asked, not answered: nothing is claimed.
    assert!(!unusable(&page, cx));
    assert!(!shown(cx, "sessions-records-unusable"));

    page.update(cx, |page, cx| {
        page.set_records(records(Vec::new(), false, false), cx)
    });
    cx.run_until_parked();
    assert!(unusable(&page, cx));
    let said = bounds_if_any(cx, "sessions-records-unusable").expect("the words that say so");
    // And not that there is no record: nobody could look. Fails if
    // `record_blocks` says so without asking `usable`.
    assert!(!shown(cx, "sessions-records-none"));
    // First in the section: above what a record is.
    let what = bounds_if_any(cx, "sessions-records-what").expect("what is kept");
    assert!(said.origin.y < what.origin.y, "{said:?} above {what:?}");

    page.update(cx, |page, cx| {
        page.set_records(Records::Refused("no".to_owned()), cx)
    });
    cx.run_until_parked();
    assert!(!unusable(&page, cx));
    assert!(!shown(cx, "sessions-records-unusable"));
}

// Fails if `record_line` in `src/sessions_page/records.rs` says "runs
// isolated now" of an entry without an end whose pane is not open (drop the
// look at `line.open`), or if the three ways a line can read share their
// words.
#[test]
fn an_entry_without_an_end_runs_now_only_while_its_pane_is_open() {
    for locale in ["en", "de"] {
        let runs = mimir_ui::text("sessions.record_runs", locale);
        let unknown = mimir_ui::text("sessions.record_end_unknown", locale);
        let ran = mimir_ui::text("sessions.record_ran", locale);
        assert!(runs != unknown && runs != ran && unknown != ran, "{locale}");
    }
    assert!(mimir_ui::text("sessions.record_end_unknown", "en").contains("end not known"));
    assert!(mimir_ui::text("sessions.record_end_unknown", "de").contains("Ende nicht bekannt"));
    // The line the page builds from says which of the two it is.
    let open = record(7, None, None);
    let left_behind = RecordLine {
        open: false,
        ..record(7, None, None)
    };
    assert!(open.open && open.until_ms.is_none());
    assert!(!left_behind.open && left_behind.until_ms.is_none());
    assert_ne!(open, left_behind);
}

// Fails if a way an isolation began or ended has no words of its own in
// both languages (`how_text` in `src/sessions_page/records.rs` and the
// locale files).
#[test]
fn how_an_isolation_began_and_ended_has_its_own_words() {
    for locale in ["en", "de"] {
        let words: Vec<String> = [
            "sessions.record_by_user",
            "sessions.record_by_began",
            "sessions.record_by_unproven",
            "sessions.record_ended_lifted",
            "sessions.record_ended_gone",
        ]
        .into_iter()
        .map(|key| mimir_ui::text(key, locale))
        .collect();
        let distinct: std::collections::BTreeSet<&String> = words.iter().collect();
        assert_eq!(distinct.len(), words.len(), "{locale}: {words:?}");
        // A key that is missing reads as itself.
        assert!(
            words.iter().all(|text| !text.starts_with("sessions.")),
            "{words:?}"
        );
    }
}

// R4-M5, and the rule of 27 December 2026 for what carries no seal: resuming
// needs no vault, but where there is one every session resumes isolated
// (`IsolatedPanes::vouched`). So one text names the vault, and has to: the
// note on what is always isolated. Fails if any other text of the page or a
// notice about resuming names it (it would ask for one), or if the note
// leaves out what it changes.
#[test]
fn only_the_note_on_isolation_names_a_vault_and_says_what_it_changes() {
    const NOTE: &str = "sessions.note_isolated: ";
    for (locale, word, says) in [
        ("en", "vault", "with a vault every one"),
        ("de", "tresor", "mit einem Tresor jede"),
    ] {
        let file = format!("{}/locales/{locale}.yml", env!("CARGO_MANIFEST_DIR"));
        let texts = std::fs::read_to_string(&file).expect("the locale file");
        let mut seen = 0;
        for line in texts.lines() {
            let of_the_page = line.starts_with("sessions.") || line.starts_with("notice.resume");
            if !of_the_page {
                continue;
            }
            seen += 1;
            if line.starts_with(NOTE) {
                assert!(line.contains(says), "{locale}: {line}");
                continue;
            }
            assert!(!line.to_lowercase().contains(word), "{locale}: {line}");
        }
        assert!(
            seen > 40,
            "{locale}: only {seen} texts of the page were found"
        );
    }
}

// R3-M1, R3-M2. Fails if `SessionsPage::resume_terms` in
// `src/sessions_page/records.rs` cleans or cuts the line (it has to be the
// text the core gave), says anything but the core's word on whether the
// pane opens isolated (`listed.resume_isolated`), or assumes "not
// isolated" for a session that is not on the page.
#[gpui::test]
fn what_a_resume_carries_is_the_line_as_the_core_gave_it_and_the_cores_word_on_isolation(
    cx: &mut TestAppContext,
) {
    let (page, cx) = open(cx);
    let terms = |page: &Entity<SessionsPage>, cx: &mut VisualTestContext| {
        page.read_with(cx, |page, _| page.resume_terms(PROJECT, ID))
    };

    page.update(cx, |page, cx| {
        page.set_listing(None, answered(vec![session(Some(LINE), false)]), cx)
    });
    cx.run_until_parked();
    // Two blanks in a row and the quotes stay as they are.
    assert_eq!(terms(&page, cx), (Some(LINE.to_owned()), false));

    page.update(cx, |page, cx| {
        page.set_listing(None, answered(vec![session(Some(LINE), true)]), cx)
    });
    assert_eq!(terms(&page, cx), (Some(LINE.to_owned()), true));

    page.update(cx, |page, cx| {
        page.set_listing(None, answered(vec![session(None, true)]), cx)
    });
    assert_eq!(terms(&page, cx), (None, true));

    // Not on the page: no line, and isolated.
    assert_eq!(
        page.read_with(cx, |page, _| page
            .resume_terms(PROJECT, "another-session-id")),
        (None, true)
    );
}

// R3-M2. Fails if the action of a row that will open isolated says the
// same as any other (`opens_isolated` not asked in `session_block` of
// `src/sessions_page/rows.rs`), if the line that says why is missing or
// stands under a row that opens as ever, or if the two labels are the same
// words.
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
        page.set_listing(None, answered(vec![session(Some(LINE), false)]), cx)
    });
    cx.run_until_parked();
    let plain = width(cx);
    assert!(!shown(cx, "sessions-isolated-why-0"));

    page.update(cx, |page, cx| {
        page.set_listing(None, answered(vec![session(Some(LINE), true)]), cx)
    });
    cx.run_until_parked();
    // The longer words take more room: the action says more than before.
    assert!(width(cx) > plain);
    assert!(shown(cx, "sessions-isolated-why-0"));

    // A session a pane shows is not resumed: it opens nothing, isolated or
    // not, and says nothing of it.
    let mut running = session(Some(LINE), true);
    running.pane = Some(PaneId(7));
    page.update(cx, |page, cx| {
        page.set_listing(None, answered(vec![running]), cx)
    });
    cx.run_until_parked();
    assert!(!shown(cx, "sessions-isolated-why-0"));
}

// R5-L3. Fails if `all_isolated_block` in `src/sessions_page/records.rs`
// is no longer called before the rows in `render` (the sentence would be
// gone, or stand below the sessions it is about), if it stands although
// the records can be read, or if the row's own reason keeps its long
// sentence while the one above already says it (`unusable` dropped in
// `session_block` of `src/sessions_page/rows.rs`).
#[gpui::test]
fn while_the_records_cannot_be_read_one_sentence_above_the_rows_says_why(cx: &mut TestAppContext) {
    let (page, cx) = open(cx);
    page.update(cx, |page, cx| {
        page.set_listing(None, answered(vec![session(Some(LINE), true)]), cx);
        page.set_records(records(Vec::new(), false, true), cx);
    });
    cx.run_until_parked();
    // The records can be read: the row says its own reason, nothing above.
    assert!(!shown(cx, "sessions-all-isolated"));
    let own_reason = bounds_if_any(cx, "sessions-isolated-why-0")
        .expect("the reason under the row")
        .size
        .width;

    page.update(cx, |page, cx| {
        page.set_records(records(Vec::new(), false, false), cx)
    });
    cx.run_until_parked();
    let above = bounds_if_any(cx, "sessions-all-isolated").expect("the sentence above the rows");
    let row = bounds_if_any(cx, "sessions-row-0").expect("the row");
    assert!(above.origin.y < row.origin.y, "{above:?} above {row:?}");
    // Under the row only that it opens isolated: both are there, and the
    // words are the short ones.
    assert!(shown(cx, "sessions-isolated-why-0"));
    for locale in ["en", "de"] {
        let short = mimir_ui::text("sessions.opens_isolated", locale);
        let long = mimir_ui::text("sessions.resume_isolated_why", locale);
        assert!(long.starts_with(&short), "{locale}: {long}");
        assert!(short.chars().count() < 20, "{locale}: {short}");
        // True for a host as for this machine, and nothing about a
        // confirmation this branch does not have (finding R5-L4).
        let above = mimir_ui::text("sessions.all_isolated", locale);
        for text in [
            &long,
            &above,
            &mimir_ui::text("sessions.note_isolated", locale),
        ] {
            for wrong in [
                "this machine",
                "diesem Rechner",
                "confirmation",
                "Bestätigung",
            ] {
                assert!(!text.contains(wrong), "{locale}: {wrong:?} in {text}");
            }
        }
    }
    let _ = own_reason;

    // No session to resume: nothing to say about resuming.
    page.update(cx, |page, cx| {
        page.set_listing(None, answered(Vec::new()), cx)
    });
    cx.run_until_parked();
    assert!(!shown(cx, "sessions-all-isolated"));
}

// Fails if the page passes over that the records carry no seal
// (`all_isolated_why` in `src/sessions_page/records.rs` answering `None` for
// `unsealed`), hides the records for it, calls them unreadable, or does not
// say since when they are whole.
#[gpui::test]
fn records_without_a_seal_are_listed_and_the_page_says_why_everything_opens_isolated(
    cx: &mut TestAppContext,
) {
    let (page, cx) = open(cx);
    page.update(cx, |page, cx| {
        page.set_listing(None, answered(vec![session(Some(LINE), true)]), cx);
        let told = Records::Answered {
            lines: vec![record(4, None, Some(NOW - HOUR))],
            more: false,
            now_ms: NOW,
            usable: true,
            known_since_ms: Some(NOW - 4 * HOUR),
            unsealed: true,
        };
        page.set_records(told, cx);
    });
    cx.run_until_parked();

    assert!(shown(cx, "sessions-record-0"));
    assert!(shown(cx, "sessions-records-unsealed"));
    assert!(shown(cx, "sessions-records-since"));
    assert!(!shown(cx, "sessions-records-unusable"));
    assert!(!page.read_with(cx, |page, _| page.records_unusable()));
    // Once above the rows, before the user chooses one.
    let above = bounds_if_any(cx, "sessions-all-isolated").expect("the sentence above the rows");
    let row = bounds_if_any(cx, "sessions-row-0").expect("the row");
    assert!(above.origin.y < row.origin.y, "{above:?} above {row:?}");
    for locale in ["en", "de"] {
        assert_ne!(
            mimir_ui::text("sessions.all_isolated", locale),
            mimir_ui::text("sessions.all_isolated_unsealed", locale)
        );
    }
}
