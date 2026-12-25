//! The store of single entries: one file per entry, with an id, the time of
//! the last change and the device that made it. Deleting leaves a mark.

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use mimir_core::store::testing::RawStore;
use mimir_core::store::{Entry, Store, StoreError};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[path = "store/damaged.rs"]
mod damaged;
#[path = "store/deleting.rs"]
mod deleting;
#[path = "store/directory_and_device.rs"]
mod directory_and_device;
#[path = "store/entries.rs"]
mod entries;
#[path = "store/refused.rs"]
mod refused;
#[path = "store/several_stores.rs"]
mod several_stores;

const KIND: &str = "profiles";
const FIRST: &str = "00000000000000000000000000000001";
const SECOND: &str = "00000000000000000000000000000002";
const THIRD: &str = "0000000000000000000000000000000a";
/// The largest file that is read as an entry.
const MAX_ENTRY_BYTES: usize = 1 << 20;

/// What a caller keeps: here an SSH profile, without anything secret.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    name: String,
    host: String,
    port: u16,
}

fn profile(name: &str) -> Profile {
    Profile {
        name: name.to_owned(),
        host: format!("{name}.example"),
        port: 22,
    }
}

struct Setup {
    /// Holds the directory of the store and nothing else.
    outer: tempfile::TempDir,
    /// The directory of the store; the store made it.
    root: PathBuf,
    store: Store,
    /// What the clock of the store shows. It starts at 1000.
    now: Arc<AtomicU64>,
}

fn setup() -> Setup {
    let outer = tempfile::tempdir().unwrap();
    let root = outer.path().join("store");
    let now = Arc::new(AtomicU64::new(1_000));
    let clock = {
        let now = now.clone();
        move || now.load(Ordering::SeqCst)
    };
    let store = Store::open_with_clock(&root, clock).expect("the store opens");
    Setup {
        outer,
        root,
        store,
        now,
    }
}

fn entry_file(root: &Path, id: &str) -> PathBuf {
    root.join(KIND).join(format!("{id}.json"))
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// Everything below `directory`, as paths from there, in order.
fn tree(directory: &Path) -> Vec<String> {
    fn walk(base: &Path, directory: &Path, found: &mut Vec<String>) {
        for item in std::fs::read_dir(directory).unwrap() {
            let path = item.unwrap().path();
            let below = path.strip_prefix(base).unwrap();
            found.push(below.to_string_lossy().into_owned());
            if path.is_dir() {
                walk(base, &path, found);
            }
        }
    }
    let mut found = Vec::new();
    walk(directory, directory, &mut found);
    found.sort();
    found
}

fn ids<T>(entries: &[Entry<T>]) -> Vec<&str> {
    entries.iter().map(|entry| entry.id.as_str()).collect()
}

fn is_id(text: &str) -> bool {
    text.len() == 32 && text.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

/// The entry, which has to be there and readable.
fn stored(store: &Store, id: &str) -> Entry<Profile> {
    store
        .raw_get(KIND, id)
        .expect("the entry can be read")
        .expect("the entry is there")
}

/// The file of an entry as JSON.
fn on_disk(root: &Path, id: &str) -> Value {
    let text = std::fs::read_to_string(entry_file(root, id)).unwrap();
    serde_json::from_str(&text).expect("the file is JSON")
}

/// The text of a file for the entry `SECOND`: `whole` with that id and one
/// change.
fn changed(whole: &Value, change: impl FnOnce(&mut Value)) -> String {
    let mut entry = whole.clone();
    entry["id"] = json!(SECOND);
    change(&mut entry);
    entry.to_string()
}

fn without(entry: &mut Value, field: &str) {
    entry.as_object_mut().unwrap().remove(field).unwrap();
}
