//! The steps of the end have the deadlines the core states in one place
//! (`mimir_core::deadlines`; finding C9 of the review of 24 December 2026).

use mimir_core::audit::RECORD_PATIENCE;
use mimir_core::deadlines;
use mimir_ui::ending;

/// Fails if a deadline of the end is set in the window again, apart from
/// the others: the two steps that write into the log had two seconds while
/// one entry waited three.
#[test]
fn the_window_ends_by_the_deadlines_that_are_stated_with_the_patience_of_the_log() {
    assert_eq!(ending::CHANGES_DEADLINE, deadlines::END_CHANGES);
    assert_eq!(ending::CLIENTS_DEADLINE, deadlines::END_CLIENTS);
    assert_eq!(ending::TEST_DEADLINE, deadlines::END_TEST);
    assert_eq!(ending::CORE_DEADLINE, deadlines::END_CORE);
    assert_eq!(ending::THREADS_DEADLINE, deadlines::END_THREADS);
    assert!(ending::CHANGES_DEADLINE > RECORD_PATIENCE);
    assert!(ending::CLIENTS_DEADLINE > RECORD_PATIENCE);
}
