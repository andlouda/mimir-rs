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

/// Finding M1.3 of the review of the fixes of 25 December 2026: on the page
/// "AI" the user confirms the mode of this machine's hook, and switches it off
/// in the same row, which is still there. The hook asks, whether the thread
/// had got to the yes by then or not.
///
/// Fails, with the thread held, if `GateWork::take_away` counts nothing as
/// taken and `Gate::discard` asks for the row to be listed; with the yes
/// carried out, if `Gate::discard` asks for that.
#[test]
fn switching_off_outlasts_a_yes_to_the_same_row() {
    for waits in [true, false] {
        let directory = tempfile::tempdir().unwrap();
        let gate = gate(directory.path());
        let store = Store::open(&directory.path().join("data")).unwrap();
        let planted = serde_json::json!({"hooks_mode": "only_bar"});
        let id = "bb11bb11bb11bb11bb11bb11bb11bb11";
        store.put("local_hook_mode", id, &planted).unwrap();
        let shown = gate.unconfirmed().remove(0);
        let work = GateWork::start().expect("a thread");
        let go = held(&work);
        let (yes, no) = (shown.clone(), shown.clone());
        work.give(&gate, move |gate, clicked| {
            gate.confirm(clicked, &yes);
        });
        if !waits {
            go.send(()).unwrap();
            assert!(work.done_within(LONG));
            assert!(gate.local_hook_mode().counts, "the yes was carried out");
        }
        work.take_away(&gate, &shown, move |gate, clicked| {
            gate.discard(clicked, &no);
        });
        if waits {
            go.send(()).unwrap();
        }
        assert!(work.done_within(LONG));
        assert!(!gate.local_hook_mode().counts, "waits: {waits}");
        assert_eq!(gate.local_hook_mode().says, None, "waits: {waits}");
    }
}

/// Finding H4.1 of the review of the fixes of 25 December 2026: the user
/// confirms a list, and before the thread got to it a mode that names the list.
/// At that click the page still said that the list comes first, so the mode
/// waits on. The same for a choice on the page "Hooks" behind a rule that is
/// taken out.
///
/// Fails if `Gate::confirm` looks at the list only when its turn comes, or if
/// `change_bars` does not take the list along from the click.
#[test]
fn a_mode_is_given_only_by_the_list_as_it_was_at_the_click() {
    let directory = tempfile::tempdir().unwrap();
    let gate = gate(directory.path());
    let store = Store::open(&directory.path().join("data")).unwrap();
    let list = "bb11bb11bb11bb11bb11bb11bb11bb11";
    let planted = serde_json::json!({"name": "Theirs", "rules": [["shred"], ["dd"]]});
    store.put("bar_set", list, &planted).unwrap();
    let mode = serde_json::json!({"hooks_mode": "only_bar", "bar_set": list});
    store.put("local_hook_mode", list, &mode).unwrap();
    let work = GateWork::start().expect("a thread");
    let go = held(&work);
    let shown = gate.unconfirmed();
    assert_eq!(shown.len(), 2);
    let (modes, lists): (Vec<_>, Vec<_>) =
        shown.into_iter().partition(|entry| entry.list.is_some());
    for entry in lists.into_iter().chain(modes) {
        work.give(&gate, move |gate, clicked| {
            gate.confirm(clicked, &entry);
        });
    }
    go.send(()).unwrap();
    assert!(work.done_within(LONG));
    let left = gate.unconfirmed();
    assert_eq!(left.len(), 1, "the list has its seal, the mode waits");
    assert!(!gate.local_hook_mode().counts);
    // Now the page shows that the list stands.
    assert!(gate.confirm(gate.clicked(), &left[0]));
    assert!(gate.local_hook_mode().counts);

    change_bars(&work, &gate, BarChange::LocalAsks, |_| {});
    let go = held(&work);
    let taken = BarChange::RuleRemoved {
        list: list.to_owned(),
        rule: rule("dd"),
    };
    change_bars(&work, &gate, taken, |_| {});
    let chosen = || BarChange::LocalOnlyBar(Some(list.to_owned()));
    change_bars(&work, &gate, chosen(), |_| {});
    go.send(()).unwrap();
    assert!(work.done_within(LONG));
    assert!(!gate.local_hook_mode().counts, "chosen with one rule more");
    change_bars(&work, &gate, chosen(), |_| {});
    assert!(work.done_within(LONG));
    assert!(gate.local_hook_mode().counts);
}
