//! Mimir's own log on the page "Log" (`docs/SPEC.md`, "Das Protokoll des
//! Kerns"): its entries always have room there, also in a run without access
//! for AI clients, and what could not be written is said.

use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;

use gpui::TestAppContext;
use mimir_core::security_log::SecurityLogState;
use mimir_ui::access::{audit_state, CORE_LOG_SHARE};
use mimir_ui::ai_page::LogRow;
use mimir_ui::audit_page::{self, tool_text, unwritten_text, AuditPage, AuditState};

/// A log in `directory` with these lines, for its owner alone.
fn written(directory: &Path, lines: impl Iterator<Item = String>) {
    use std::io::Write as _;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
        .unwrap();
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(directory.join("audit.log"))
        .unwrap();
    for line in lines {
        writeln!(file, "{line}").unwrap();
    }
}

fn by_a_hook(time: u64) -> String {
    format!(
        r#"{{"time":{time},"role":"hook","client":"claude-code","tool":"hook_stop","outcome":"done"}}"#
    )
}

fn by_the_user(time: u64, word: &str) -> String {
    format!(
        r#"{{"time":{time},"role":"user","client":"window","tool":"{word}","outcome":"done"}}"#
    )
}

/// Fails if the events of the hooks push the entries about the vault off the
/// page, if these push out more than their share, or if a run that cannot let
/// AI clients in shows no log.
#[test]
fn many_events_of_hooks_never_push_the_vault_off_the_page() {
    let place = tempfile::tempdir().unwrap();
    let audit = place.path().join("audit");
    let most = mimir_core::audit::MAX_READ;
    // All of the hooks' are newer.
    written(
        &audit.join("hooks"),
        (0..most as u64 + 100).map(|at| by_a_hook(1_000 + at)),
    );
    written(
        &audit.join("core"),
        ["vault_set_up", "vault_deleted"]
            .into_iter()
            .zip(1..)
            .map(|(word, time)| by_the_user(time, word)),
    );
    let core = SecurityLogState {
        audit: Some(audit.clone()),
        waiting: 2,
        lost: 1,
    };
    let state = audit_state(Err("no place for the socket"), core);
    assert_eq!(state.unavailable, None);
    assert_eq!(state.directory, Some(audit));
    assert_eq!((state.core_waiting, state.core_lost), (2, 1));
    assert_eq!(state.damaged, 0);
    assert_eq!(state.entries.len(), most);
    // The newest last, so theirs come first.
    let first: Vec<&str> = state.entries[..3]
        .iter()
        .map(|row| row.tool.as_str())
        .collect();
    assert_eq!(first, ["vault_set_up", "vault_deleted", "hook_stop"]);
    assert_eq!(state.entries[most - 1].time, 1_000 + most as u64 + 99);
    assert!(CORE_LOG_SHARE < most);
}

/// Fails if the entry about lines an earlier run lost is shown as it is
/// stored, or without its number.
#[test]
fn what_an_earlier_run_lost_is_said_in_words_with_its_number() {
    let place = tempfile::tempdir().unwrap();
    let audit = place.path().join("audit");
    let line = r#"{"time":1,"role":"core","client":"mimir","tool":"core_lines_lost","count":7,"outcome":"done"}"#;
    written(&audit.join("core"), std::iter::once(line.to_owned()));
    let core = SecurityLogState {
        audit: Some(audit),
        ..SecurityLogState::default()
    };
    let state = audit_state(Err(""), core);
    let [row]: &[LogRow; 1] = state.entries.as_slice().try_into().expect("one entry");
    let said = mimir_ui::text("audit.tool_core_lines_lost", "en");
    assert_eq!(tool_text(row), said);
    let shown = audit_page::line_of(row, None).tool;
    assert!(shown.starts_with(&said) && shown.contains('7'), "{shown}");
}

/// Fails if the page keeps back that entries could not be written, or says so
/// when none are missing.
#[gpui::test]
fn the_page_says_how_many_entries_could_not_be_written(cx: &mut TestAppContext) {
    assert_eq!(unwritten_text(0, 0), None);
    let both = unwritten_text(4, 9).expect("both are said");
    assert!(both.contains('4') && both.contains('9'), "{both}");

    cx.update(audit_page::init);
    let (page, cx) = cx.add_window_view(|_, cx| AuditPage::new(AuditState::default(), cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("audit-core-unwritten").is_none());
    for unavailable in [None, Some("no log".to_owned())] {
        let state = AuditState {
            unavailable,
            core_waiting: 4,
            ..AuditState::default()
        };
        page.update(cx, |page, cx| page.set_state(state, cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("audit-core-unwritten").is_some());
    }
}
