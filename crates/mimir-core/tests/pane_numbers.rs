//! Pane numbers are never given twice on this device (`docs/SPEC.md`,
//! "Panes", Nummer): a core with a data directory starts above every number
//! an earlier run gave, so that a number a client still holds from before a
//! restart names no pane. The programs in the panes are real ones.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mimir_core::store::testing::RawStore;
use mimir_core::store::Store;
use mimir_core::{Core, CoreOptions};
use mimir_proto::{ErrorCode, PaneId, Request, Response};
use serde_json::{json, Value};
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(20);

/// The kind of the entry that keeps the highest number given.
const KIND: &str = "pane_number";

fn start(data: Option<&Path>) -> Core {
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: data.map(Path::to_owned),
        ..CoreOptions::default()
    });
    // Whoever holds the events must keep reading; nobody here needs them.
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    core
}

async fn open(core: &Core) -> PaneId {
    let request = Request::OpenPane {
        command: Some(vec!["/bin/sh".into(), "-c".into(), "sleep 60".into()]),
        directory: None,
        session: None,
        columns: 80,
        rows: 24,
    };
    match timeout(PATIENCE, core.request(request))
        .await
        .expect("in time")
    {
        Response::PaneOpened { pane } => pane,
        other => panic!("the pane did not open: {other:?}"),
    }
}

async fn stop(core: Core) {
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
}

fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    u64::try_from(since.as_millis()).unwrap()
}

#[tokio::test]
async fn a_new_run_numbers_its_panes_above_every_number_an_earlier_run_gave() {
    let data = tempfile::tempdir().unwrap();
    let first = start(Some(data.path()));
    let mut old = Vec::new();
    for _ in 0..3 {
        old.push(open(&first).await);
    }
    // A pane closed before the end counts as well.
    let closed = first.request(Request::ClosePane { pane: old[2] }).await;
    assert_eq!(closed, Response::Done);
    stop(first).await;

    let second = start(Some(data.path()));
    let new = open(&second).await;
    assert!(old.iter().all(|old| new.0 > old.0), "{new:?} after {old:?}");
    // A number from before the restart names no pane of the new run.
    for stale in &old {
        let response = second.request(Request::ClosePane { pane: *stale }).await;
        assert!(
            matches!(
                response,
                Response::Error {
                    code: ErrorCode::UnknownPane,
                    ..
                }
            ),
            "{stale:?}: {response:?}"
        );
    }
    let also_new = open(&second).await;
    assert!(also_new.0 > new.0);
    stop(second).await;

    // And the run after that starts above the second one.
    let third = start(Some(data.path()));
    let newest = open(&third).await;
    assert!(newest.0 > also_new.0, "{newest:?} after {also_new:?}");
    stop(third).await;
}

#[tokio::test]
async fn the_highest_number_given_is_one_entry_of_this_device_and_nothing_else() {
    let data = tempfile::tempdir().unwrap();
    let core = start(Some(data.path()));
    let first = open(&core).await;
    let second = open(&core).await;
    stop(core).await;

    let store = Store::open(data.path()).unwrap();
    let listing = store.raw_list::<Value>(KIND).unwrap();
    assert!(listing.damaged.is_empty(), "{:?}", listing.damaged);
    let live: Vec<_> = listing.live().collect();
    assert_eq!(live.len(), 1, "{:?}", listing.entries);
    // A random id, this device, and the number alone: no session, no
    // name, no host.
    assert_eq!(live[0].id.len(), 32);
    assert_eq!(live[0].device, store.device());
    assert_eq!(
        live[0].value,
        Some(json!({"highest": first.0.max(second.0)}))
    );
}

#[tokio::test]
async fn a_core_without_a_data_directory_numbers_from_one_as_before() {
    let core = start(None);
    assert_eq!(open(&core).await, PaneId(1));
    assert_eq!(open(&core).await, PaneId(2));
    stop(core).await;
}

#[tokio::test]
async fn an_entry_that_cannot_be_read_makes_the_run_start_above_the_clock() {
    // What the highest number was is not known: the run takes numbers no
    // run before can have reached by counting, the milliseconds since
    // 1970, rather than guess low.
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    store
        .put(
            KIND,
            &Store::new_id().unwrap(),
            &json!({"highest": "seven"}),
        )
        .unwrap();
    let before = now_ms();

    let core = start(Some(data.path()));
    let pane = open(&core).await;
    assert!(pane.0 >= before, "{pane:?} below {before}");
    let next = open(&core).await;
    assert!(next.0 > pane.0);
    stop(core).await;

    // What it gave is kept, and the next run goes on above it.
    let core = start(Some(data.path()));
    let later = open(&core).await;
    assert!(later.0 > next.0, "{later:?} after {next:?}");
    stop(core).await;
}

#[tokio::test]
async fn the_entry_of_another_device_does_not_count_here() {
    // A later sync could bring entries of other devices into this
    // directory. Their numbers name panes there, not here.
    let data = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let theirs = Store::open(other.path()).unwrap();
    let id = Store::new_id().unwrap();
    theirs
        .put(KIND, &id, &json!({"highest": 900_000_u64}))
        .unwrap();
    let ours = Store::open(data.path()).unwrap();
    assert_ne!(ours.device(), theirs.device());
    std::fs::create_dir_all(data.path().join(KIND)).unwrap();
    std::fs::copy(
        other.path().join(KIND).join(format!("{id}.json")),
        data.path().join(KIND).join(format!("{id}.json")),
    )
    .unwrap();

    let core = start(Some(data.path()));
    assert_eq!(open(&core).await, PaneId(1));
    stop(core).await;
}
