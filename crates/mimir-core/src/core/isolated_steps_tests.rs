//! Marking by what changed during an isolation, against a host that is
//! made up: what it lists is what a test says. Above each test stands the
//! line of the program to revert to see it fail.
//!
//! The records here have no vault: what is to be marked stays owed, and
//! `has_mark` says so. That a mark reaches the vault, and stays through a
//! lock: `isolated_panes_tests.rs` and `tests/isolated_panes.rs`.

use std::sync::Mutex;

use super::*;
use crate::host::{Answer, Capabilities, FileBelow, FileInfo, HostError, Session, SessionSpec};

const A: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";
const B: &str = "11111111-2222-4333-8444-555555555555";
const C: &str = "22222222-2222-4333-8444-555555555555";

/// A host whose sessions are a list in memory: project, id, time, size.
struct Listed {
    files: Mutex<Vec<(String, String, u64, u64)>>,
    /// The host cannot be asked.
    away: Mutex<bool>,
}

impl Listed {
    fn with(files: &[(&str, &str, u64, u64)]) -> Arc<Self> {
        let host = Arc::new(Self {
            files: Mutex::new(Vec::new()),
            away: Mutex::new(false),
        });
        host.set(files);
        host
    }

    fn set(&self, files: &[(&str, &str, u64, u64)]) {
        *self.files.lock().unwrap() = files
            .iter()
            .map(|(project, id, time, size)| ((*project).to_owned(), (*id).to_owned(), *time, *size))
            .collect();
    }
}

impl Host for Listed {
    fn name(&self) -> String {
        "listed".to_owned()
    }

    fn capabilities(&self) -> Answer<'_, Capabilities> {
        Box::pin(async {
            Capabilities {
                read_files: true,
                ..Capabilities::default()
            }
        })
    }

    fn open(&self, _spec: SessionSpec) -> Result<Session, HostError> {
        Err(HostError::NotSupported("start programs"))
    }

    fn sessions(&self) -> Answer<'_, Vec<String>> {
        Box::pin(async { Vec::new() })
    }

    fn end_session<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<(), HostError>> {
        Box::pin(async { Ok(()) })
    }

    fn list_files_one_below<'a>(
        &'a self,
        _directory: &'a HomePath,
    ) -> Answer<'a, Result<Vec<FileBelow>, HostError>> {
        Box::pin(async move {
            if *self.away.lock().unwrap() {
                return Err(HostError::NotConnected);
            }
            let files = self.files.lock().unwrap();
            Ok(files
                .iter()
                .map(|(project, id, time, size)| FileBelow {
                    directory: project.clone(),
                    file: FileInfo {
                        name: format!("{id}.jsonl"),
                        modified_ms: *time,
                        size: *size,
                    },
                })
                .collect())
        })
    }
}

fn snapshot(files: &[(&str, &str, u64, u64)]) -> Snapshot {
    files
        .iter()
        .map(|(project, id, time, size)| (((*project).to_owned(), (*id).to_owned()), (*time, *size)))
        .collect()
}

fn named(sessions: &[(&str, &str)]) -> Vec<(String, String)> {
    sessions
        .iter()
        .map(|(project, id)| ((*project).to_owned(), (*id).to_owned()))
        .collect()
}

fn told(scope: Option<&str>, last: bool) -> Told {
    Told {
        scope: scope.map(str::to_owned),
        exempt: BTreeSet::new(),
        last,
    }
}

/// A pane that is isolated on the host, with the work for it begun.
async fn watched(host: &Arc<Listed>) -> (IsolatedPanes, PaneId) {
    let panes = IsolatedPanes::new(None, None);
    let pane = PaneId(7);
    panes.note(pane, true);
    assert!(panes.start(pane, None, Some(host.clone() as Arc<dyn Host>)));
    panes.begin(pane, None).await;
    (panes, pane)
}

/// Whether the session is to be marked: owed to the vault there is not.
fn owed(panes: &IsolatedPanes, project: &str, id: &str) -> bool {
    panes.records.has_mark(None, project, id) == Ok(true)
}

// Fails if `changed` compares by the name alone (a session that grew is
// not seen), takes what did not change, looks beyond the scope, or takes
// what a hook gave to another pane.
#[test]
fn what_is_new_or_has_another_time_or_size_changed() {
    let before = snapshot(&[("-a", A, 10, 5), ("-a", B, 10, 5), ("-b", C, 10, 5)]);
    let now = snapshot(&[("-a", A, 10, 5), ("-a", B, 11, 5), ("-b", C, 10, 6), ("-c", A, 1, 1)]);
    let none = BTreeSet::new();

    assert_eq!(
        changed(Some(&before), &now, None, &none),
        named(&[("-a", B), ("-b", C), ("-c", A)])
    );
    assert_eq!(changed(Some(&before), &now, Some("-a"), &none), named(&[("-a", B)]));
    let exempt: BTreeSet<(String, String)> = named(&[("-b", C)]).into_iter().collect();
    assert_eq!(
        changed(Some(&before), &now, None, &exempt),
        named(&[("-a", B), ("-c", A)])
    );
    // A time that went back is a change too: only equal is unchanged.
    let back = snapshot(&[("-a", A, 9, 5)]);
    assert_eq!(changed(Some(&before), &back, None, &none), named(&[("-a", A)]));
    // No listing before: what changed cannot be told, so all of it did.
    assert_eq!(changed(None, &before, Some("-a"), &none), named(&[("-a", A), ("-a", B)]));
    assert_eq!(changed(None, &before, None, &none).len(), 3);
}

// Fails if `since` takes a session changed before the time the entry
// carries, leaves one out at exactly that time, or takes "no time" for
// "nothing".
#[test]
fn an_open_entry_is_resolved_to_what_changed_since_its_time() {
    let listed = snapshot(&[("-a", A, 100, 1), ("-a", B, 200, 1), ("-b", C, 300, 1)]);

    assert_eq!(since(&listed, Some(200)), Some(named(&[("-a", B), ("-b", C)])));
    assert_eq!(since(&listed, Some(301)), Some(Vec::new()));
    // The machine could not be listed when the pane was isolated.
    assert_eq!(since(&listed, None).map(|all| all.len()), Some(3));
    assert_eq!(newest(&listed), 300);
    assert_eq!(newest(&Snapshot::new()), 0);
}

// Finding R3-H3. Fails if `IsolatedPanes::step` marks nothing for a pane
// in which nobody found an agent (mark only what was attributed), or does
// not take the new listing as the one to compare with next time.
#[tokio::test]
async fn every_session_that_changed_while_a_pane_is_isolated_is_marked() {
    let host = Listed::with(&[("-a", A, 10, 5), ("-b", B, 10, 5)]);
    let (panes, pane) = watched(&host).await;
    // Nothing changed yet: nothing is to be marked.
    panes.step(pane, told(None, false)).await;
    assert!(!owed(&panes, "-a", A) && !owed(&panes, "-b", B));

    // One grows, one is new, in two projects; no agent was found.
    host.set(&[("-a", A, 11, 9), ("-b", B, 10, 5), ("-b", C, 12, 1)]);
    panes.step(pane, told(None, false)).await;

    assert!(owed(&panes, "-a", A));
    assert!(owed(&panes, "-b", C));
    assert!(!owed(&panes, "-b", B));
    assert!(panes.holds(pane));
}

// Fails if `IsolatedPanes::step` marks beyond the project of the agent the
// round found, or keeps the old listing after a step with a scope (what
// changed elsewhere meanwhile would be marked by a later step).
#[tokio::test]
async fn with_the_agent_found_only_its_project_is_marked_in_that_step() {
    let host = Listed::with(&[("-a", A, 10, 5), ("-b", B, 10, 5)]);
    let (panes, pane) = watched(&host).await;

    host.set(&[("-a", A, 11, 9), ("-b", B, 11, 9)]);
    panes.step(pane, told(Some("-a"), false)).await;
    assert!(owed(&panes, "-a", A));
    assert!(!owed(&panes, "-b", B));

    // The next step finds no agent: only what changed since is marked.
    host.set(&[("-a", A, 11, 9), ("-b", B, 11, 9), ("-b", C, 20, 1)]);
    panes.step(pane, told(None, false)).await;
    assert!(owed(&panes, "-b", C));
    assert!(!owed(&panes, "-b", B));
}

// Finding R3-H3. Fails if the last step of a pane (`told.last`) marks
// nothing, or if the pane leaves the set before it (`IsolatedPanes::end`):
// what was written between the last round and the end would stay
// unmarked.
#[tokio::test]
async fn the_end_of_an_isolation_marks_what_changed_up_to_it() {
    let host = Listed::with(&[("-a", A, 10, 5)]);
    let (panes, pane) = watched(&host).await;
    host.set(&[("-a", A, 10, 5), ("-a", B, 30, 1)]);

    assert!(panes.end(pane));
    assert!(!panes.holds(pane));
    panes.step(pane, told(None, true)).await;

    assert!(owed(&panes, "-a", B));
    assert!(panes.watched(pane).is_none());
}

// Fails if a machine that could not be listed when its pane was isolated
// counts as "nothing changed" once it can (`changed` with no listing
// before answering nothing): everything there is to be marked.
#[tokio::test]
async fn a_machine_that_could_not_be_listed_at_first_has_everything_marked_later() {
    let host = Listed::with(&[("-a", A, 10, 5)]);
    *host.away.lock().unwrap() = true;
    let (panes, pane) = watched(&host).await;
    assert!(panes.watched(pane).unwrap().snapshot.is_none());
    // Still away: the step changes nothing.
    panes.step(pane, told(None, false)).await;
    assert!(!owed(&panes, "-a", A));

    *host.away.lock().unwrap() = false;
    panes.step(pane, told(None, false)).await;

    assert!(owed(&panes, "-a", A));
}
