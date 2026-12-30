//! What the page "Verlauf" says about what the record keeps (finding M5 of
//! the audit of the hooks on hosts; "Aufzeichnung der Agenten" in
//! docs/SPEC.md): how many lines were counted and not stored, how many
//! entries were pushed out and when, and that the record of an SSH pane is
//! what the host chose to report.
//!
//! The tests run in English; the words of both languages are checked by
//! key.

use gpui::{px, size, TestAppContext, VisualTestContext};
use mimir_proto::{PaneId, RecordLevel, RecordLimited, RecordStatus};
use mimir_ui::page::WIDE_FROM;
use mimir_ui::record_page::{self, KeptLine, RecordFor, RecordKept, RecordPage, RecordState};

/// 15 January 2027, 08:00:00 UTC.
const NOW: u64 = 1_800_000_000_000;

fn pane(pane: u64) -> RecordFor {
    RecordFor::Pane {
        pane: PaneId(pane),
        name: "agent".into(),
        digit: Some(1),
    }
}

fn host() -> RecordFor {
    RecordFor::Host {
        profile: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
        label: "agent-vm".into(),
    }
}

fn limited(pane: Option<u64>, over_budget: u64, pushed_out: u64, at: u64) -> RecordLimited {
    RecordLimited {
        pane: pane.map(PaneId),
        over_budget,
        over_budget_at_ms: (over_budget > 0).then_some(at),
        pushed_out,
        pushed_out_at_ms: (pushed_out > 0).then_some(at + 1000),
        unwritten: 0,
        unwritten_at_ms: None,
    }
}

fn status(limited: Vec<RecordLimited>) -> RecordStatus {
    RecordStatus {
        place: None,
        local: RecordLevel::Actions,
        local_stored: None,
        bytes: 0,
        max_bytes: 256 << 20,
        max_pane_bytes: 20 << 20,
        max_age_days: 30,
        encrypted: true,
        dropped: 0,
        sealing: true,
        key_check: None,
        waiting: 0,
        lost: 0,
        plain_files: 0,
        plain_bytes: 0,
        plain_oldest_ms: None,
        plain_newest_ms: None,
        pane_hour_bytes: 512 * 1024,
        limited,
        earlier: None,
        limits_file: None,
        never_kept: None,
    }
}

fn shown(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

// Fails with `true` in the place of `*page == pane` in `RecordKept::of`
// (the page of a pane would say the numbers of another pane), and without
// the arm for no pane there.
#[test]
fn a_pane_is_told_its_own_numbers_and_a_host_those_of_all_panes() {
    let told = status(vec![
        limited(None, 0, 9, NOW + 50_000),
        limited(Some(3), 100, 42, NOW + 5_000),
        limited(Some(4), 7, 0, NOW + 9_000),
    ]);
    let of_pane = RecordKept::of(&told, &pane(3));
    assert!(!of_pane.all_panes);
    assert_eq!(
        (of_pane.hour_bytes, of_pane.pane_bytes),
        (512 * 1024, 20 << 20)
    );
    assert_eq!(of_pane.over_budget, 100);
    assert_eq!(of_pane.over_budget_at, Some(NOW + 5_000));
    assert_eq!(of_pane.pushed_out, 42);
    assert_eq!(of_pane.pushed_out_at, Some(NOW + 6_000));
    // What cannot be told of a pane is said on every page.
    assert_eq!(of_pane.pushed_out_unknown, 9);
    assert_eq!(of_pane.pushed_out_unknown_at, Some(NOW + 51_000));

    let of_host = RecordKept::of(&told, &host());
    assert!(of_host.all_panes);
    assert_eq!(of_host.over_budget, 107);
    assert_eq!(of_host.over_budget_at, Some(NOW + 9_000));
    assert_eq!(of_host.pushed_out, 42);
    assert_eq!(of_host.pushed_out_unknown, 9);

    // A pane nothing happened to, and a status that says nothing.
    let quiet = RecordKept::of(&told, &pane(8));
    assert_eq!((quiet.over_budget, quiet.pushed_out), (0, 0));
    assert_eq!(
        RecordKept::of(&status(Vec::new()), &pane(3)),
        RecordKept::default()
    );
}

// Fails without the three `if self.… > 0` blocks of `RecordKept::happened`
// (nothing is said), and if a sentence were made while nothing happened.
#[test]
fn the_sentences_say_how_many_went_and_when() {
    rust_i18n::set_locale("en");
    assert!(RecordKept::default().happened().is_empty());

    let kept = RecordKept::of(
        &status(vec![
            limited(None, 0, 9, NOW + 50_000),
            limited(Some(3), 100, 42, NOW + 5_000),
        ]),
        &pane(3),
    );
    let lines = kept.happened();
    let kinds: Vec<KeptLine> = lines.iter().map(|(kind, _)| *kind).collect();
    assert_eq!(
        kinds,
        [
            KeptLine::PushedOut,
            KeptLine::PushedOutUnknown,
            KeptLine::OverBudget
        ]
    );
    let pushed = &lines[0].1;
    assert!(
        pushed.starts_with("42 entries of this pane were pushed out"),
        "{pushed}"
    );
    assert!(pushed.contains("on 2027-01-15 at 08:00:06 UTC"), "{pushed}");
    assert!(pushed.contains("record_dropped"), "{pushed}");
    let unknown = &lines[1].1;
    assert!(
        unknown.starts_with("9 entries of sealed files"),
        "{unknown}"
    );
    assert!(unknown.contains("08:00:51 UTC"), "{unknown}");
    let over = &lines[2].1;
    assert!(
        over.starts_with("At least 100 lines of this pane were counted and not stored"),
        "{over}"
    );
    assert!(over.contains("on 2027-01-15 at 08:00:05 UTC"), "{over}");

    // The page of a host says that the numbers are of all panes.
    let all = RecordKept::of(&status(vec![limited(Some(3), 1, 2, NOW)]), &host()).happened();
    assert!(all[0].1.contains("of all panes together"), "{}", all[0].1);
    assert!(all[1].1.contains("of all panes together"), "{}", all[1].1);

    // The note names the budget and what a pane keeps.
    let note = RecordKept::default().note_text();
    assert!(note.contains("At most 512 KiB per pane and hour"), "{note}");
    assert!(note.contains("more than 20 MiB"), "{note}");
}

// Fails if a key of `record_page/kept.rs` is missing in a language, and if
// the honest sentence about a host were taken out of the note.
#[test]
fn the_words_are_there_in_both_languages() {
    let keys = [
        "record.kept_title",
        "record.kept",
        "record.kept_over",
        "record.kept_over_all",
        "record.kept_pushed",
        "record.kept_pushed_all",
        "record.kept_pushed_unknown",
    ];
    for key in keys {
        for locale in ["de", "en"] {
            let text = mimir_ui::text(key, locale);
            assert!(
                !text.is_empty() && text != key,
                "{key} is missing in {locale}"
            );
        }
    }
    assert!(mimir_ui::text("record.kept", "en").contains("what the host chose to report"));
    assert!(mimir_ui::text("record.kept", "de").contains("was der Host gemeldet hat"));
    for locale in ["de", "en"] {
        for key in ["record.place", "record.place_plain"] {
            assert!(
                mimir_ui::text(key, locale).contains("20 MiB"),
                "{key} {locale}"
            );
        }
    }
}

// Fails without `self.kept_blocks(&mut blocks)` in the `render` of the
// page, and without `self.kept_note()` among its notes.
#[gpui::test]
fn the_page_says_what_went_only_when_something_went(cx: &mut TestAppContext) {
    cx.update(record_page::init);
    let (page, cx) =
        cx.add_window_view(|_window, cx| RecordPage::new(RecordState::empty(pane(3)), cx));
    cx.simulate_resize(size(px(WIDE_FROM + 286.), px(2400.)));
    cx.run_until_parked();
    // The note is always there; nothing happened, so no sentence.
    assert!(shown(cx, "record-kept"));
    for line in [
        KeptLine::PushedOut,
        KeptLine::PushedOutUnknown,
        KeptLine::OverBudget,
    ] {
        assert!(!shown(cx, line.selector()), "{line:?}");
    }

    let mut state = RecordState::empty(pane(3));
    state.kept = RecordKept::of(&status(vec![limited(Some(3), 100, 42, NOW)]), &pane(3));
    page.update(cx, |page, cx| page.set_state(state, cx));
    cx.run_until_parked();
    assert!(shown(cx, KeptLine::PushedOut.selector()));
    assert!(shown(cx, KeptLine::OverBudget.selector()));
    assert!(!shown(cx, KeptLine::PushedOutUnknown.selector()));
    assert!(shown(cx, "record-kept"));
}

// Review finding AS2-5. Fails without the `status.earlier` and
// `status.limits_file` steps of `RecordKept::of`, and if what earlier runs
// counted were told under a pane of this run: pane numbers start anew
// with every run, so the gap of the old pane 3 is not the new pane 3's.
#[test]
fn what_earlier_runs_counted_is_told_as_theirs_and_the_file_is_named() {
    let told = RecordStatus {
        earlier: Some(limited(None, 350, 12, NOW + 1_000)),
        limits_file: Some("/home/dev/.local/share/mimir-rs-record.limits.json".to_owned()),
        ..status(Vec::new())
    };
    for of in [pane(3), host()] {
        let kept = RecordKept::of(&told, &of);
        // Nothing of it is this run's or this pane's.
        assert_eq!((kept.over_budget, kept.pushed_out), (0, 0));
        assert_eq!((kept.earlier_over, kept.earlier_pushed), (350, 12));
        let happened = kept.happened();
        assert_eq!(happened.len(), 1);
        assert_eq!(happened[0].0, KeptLine::Earlier);
        assert!(happened[0].1.contains("350") && happened[0].1.contains("12"));
        // The note says where the numbers are kept.
        assert!(kept.note_text().contains("mimir-rs-record.limits.json"));
    }
    // A run that keeps no such file names none.
    let plain = RecordKept::of(&status(Vec::new()), &pane(3));
    assert!(!plain.note_text().contains("limits.json"));
    assert!(plain.happened().is_empty());
}

// Fails without the `status.never_kept` step of `RecordKept::of`, if a note
// that did not read is told as nothing missing, or if a number stands without
// the time of its run.
#[test]
fn what_waited_for_the_vault_in_an_earlier_run_is_said_first_on_every_page() {
    use mimir_proto::RecordNeverKept;
    rust_i18n::set_locale("en");
    let told = |entries, since_ms, unread| {
        let status = RecordStatus {
            never_kept: Some(RecordNeverKept {
                entries,
                since_ms,
                unread,
            }),
            ..status(vec![limited(Some(3), 5, 0, NOW)])
        };
        for of in [pane(3), host()] {
            let (line, _) = RecordKept::of(&status, &of).happened().remove(0);
            assert_eq!(line, KeptLine::NeverKept);
        }
        RecordKept::of(&status, &pane(4)).happened().remove(0).1
    };
    let unknown = mimir_ui::text("record.never_kept_unknown", "en");
    let whole = told(42, Some(NOW), false);
    assert!(whole.contains("42") && whole.contains("UTC"), "{whole}");
    assert!(!whole.contains(&unknown), "{whole}");
    let part = told(42, Some(NOW), true);
    assert!(part.contains("42") && part.contains(&unknown), "{part}");
    assert_eq!(told(0, None, true), unknown);
}

// Fails if the entry of Mimir's own about what came too fast is shown as its
// code, without the number, or as an entry of the host.
#[test]
fn an_entry_about_what_came_too_fast_says_how_many() {
    rust_i18n::set_locale("en");
    let entry = mimir_proto::RecordEntry {
        time: NOW,
        pane: 3,
        event: mimir_core::record::TOO_MANY_EVENT.to_owned(),
        subject: Some("137".to_owned()),
        ..Default::default()
    };
    let row = record_page::row_of(&entry, None);
    assert_eq!(row.result, mimir_ui::text("record.event_too_many", "en"));
    assert!(
        row.what.contains("137") && row.what != "137",
        "{}",
        row.what
    );
    assert!(row.failed && !row.from_host);
}

// Review of 27 December 2026, M3. Fails if entries that could not be written
// are shown nowhere, or on the page of another pane.
#[test]
fn entries_that_could_not_be_written_are_said_first() {
    rust_i18n::set_locale("en");
    let mut one = limited(Some(3), 5, 0, NOW);
    one.unwritten = 7;
    one.unwritten_at_ms = Some(NOW + 2_000);
    let mut told = status(vec![one]);
    let kept = RecordKept::of(&told, &pane(3));
    assert_eq!((kept.unwritten, kept.unwritten_at), (7, Some(NOW + 2_000)));
    let lines = kept.happened();
    assert_eq!(lines[0].0, KeptLine::Unwritten);
    assert!(
        lines[0]
            .1
            .starts_with("7 entries of this pane could not be written"),
        "{}",
        lines[0].1
    );
    assert_eq!(RecordKept::of(&told, &pane(4)).unwritten, 0);
    let of_host = RecordKept::of(&told, &host()).happened();
    assert!(of_host[0].1.starts_with("7 entries of all panes"));

    let mut before = told.limited.remove(0);
    before.over_budget = 0;
    told.earlier = Some(before);
    let earlier = RecordKept::of(&told, &pane(4)).happened();
    assert_eq!(earlier.len(), 1);
    // Review of `aff75f1c`, M2: a number the last run could not finish is no
    // exact one.
    assert!(
        earlier[0].1.contains("at least 7 could not be written"),
        "{}",
        earlier[0].1
    );
}
