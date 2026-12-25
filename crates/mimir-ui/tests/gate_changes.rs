//! What the user chooses about bar lists while the thread of the gate waits
//! (`docs/SPEC.md`, "Ein gegebenes Recht verliert gegen ein späteres Nein"):
//! the last word holds, whatever order the thread gets to it in. Driven the
//! way the window drives it (`mimir_ui::gate_changes`).

use std::path::Path;
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::Duration;

use mimir_core::access::Gate;
use mimir_core::audit::AuditLog;
use mimir_core::seal::{MemorySeals, Seals};
use mimir_core::store::Store;
use mimir_ui::access::{GateWork, WindowExecutor};
use mimir_ui::gate_changes::change_bars;
use mimir_ui::hooks_page::BarChange;

const LONG: Duration = Duration::from_secs(20);

fn gate(directory: &Path) -> Arc<Gate> {
    let data = directory.join("data");
    let log = Arc::new(AuditLog::open(&directory.join("log")).unwrap());
    let (asks, _window) = tokio::sync::mpsc::channel(1);
    let executor = Arc::new(WindowExecutor::new(asks, Duration::from_millis(50)));
    let gate = Arc::new(Gate::new(executor, log));
    gate.use_seals(Seals::new(MemorySeals::open()));
    gate.use_store(Arc::new(Store::open(&data).unwrap()), data);
    gate
}

/// The thread waits, as for a log another Mimir holds, until something is
/// sent.
fn held(work: &GateWork) -> Sender<()> {
    let (go, wait) = channel::<()>();
    work.push(move || {
        let _ = wait.recv();
    });
    go
}

fn rule(text: &str) -> Vec<String> {
    text.split(' ').map(str::to_owned).collect()
}

/// Finding M1 of the review of 25 December 2026: "only bar", then "ask
/// again" while the thread waits. The hook asks.
///
/// Fails if `GateWork::give` takes `Gate::clicked` inside the job: the older
/// choice then counts the later one as seen and writes "only bar" over it.
#[test]
fn asking_again_outlasts_an_only_bar_that_still_waits() {
    let directory = tempfile::tempdir().unwrap();
    let gate = gate(directory.path());
    let list = gate.add_bar_list("Mine").expect("a list");
    let work = GateWork::start().expect("a thread");
    let (said, made) = channel();
    for chosen in [Some(list), None] {
        let go = held(&work);
        let said = said.clone();
        change_bars(&work, &gate, BarChange::LocalOnlyBar(chosen), move |is| {
            let _ = said.send(is);
        });
        change_bars(&work, &gate, BarChange::LocalAsks, |_| {});
        go.send(()).unwrap();
        assert!(work.done_within(LONG));
        assert_eq!(gate.local_hook_mode().says, None, "it asks");
        assert_eq!(made.recv_timeout(LONG), Ok(false), "and the window says so");
    }
    // Chosen once more with nothing after it, it holds.
    change_bars(&work, &gate, BarChange::LocalOnlyBar(None), |_| {});
    assert!(work.done_within(LONG));
    assert!(gate.local_hook_mode().counts);
}

/// The second sequence of the same finding: a rule taken out, and put in
/// again before the thread got to it. Putting it in finds it still there and
/// writes nothing, and it stays all the same.
///
/// Fails as the test above does.
#[test]
fn a_rule_put_in_again_outlasts_its_removal_that_still_waits() {
    let directory = tempfile::tempdir().unwrap();
    let gate = gate(directory.path());
    let list = gate.add_bar_list("Mine").expect("a list");
    let work = GateWork::start().expect("a thread");
    let removed = || BarChange::RuleRemoved {
        list: list.clone(),
        rule: rule("rm"),
    };
    let bars = || gate.bar_lists()[0].rules.contains(&rule("rm"));
    let go = held(&work);
    change_bars(&work, &gate, removed(), |_| {});
    let put_in = BarChange::RuleAdded {
        list: list.clone(),
        rule: rule("rm"),
    };
    change_bars(&work, &gate, put_in, |_| {});
    go.send(()).unwrap();
    assert!(work.done_within(LONG));
    assert!(bars());
    // Its removal alone takes it out.
    change_bars(&work, &gate, removed(), |_| {});
    assert!(work.done_within(LONG));
    assert!(!bars());
}
