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

#[test]
fn what_is_put_is_what_is_got() {
    let setup = setup();

    let written = setup.store.put(KIND, FIRST, &profile("pi")).unwrap();

    assert_eq!(
        written,
        Entry {
            id: FIRST.to_owned(),
            modified: 1_000,
            device: setup.store.device().to_owned(),
            deleted: None,
            value: Some(profile("pi")),
        }
    );
    assert_eq!(
        setup.store.raw_get::<Profile>(KIND, FIRST).unwrap(),
        Some(written)
    );
}

#[test]
fn putting_again_replaces_the_value_and_nothing_else_is_kept_of_the_old_one() {
    let setup = setup();
    setup.store.put(KIND, FIRST, &profile("old")).unwrap();
    setup.now.store(2_000, Ordering::SeqCst);

    setup.store.put(KIND, FIRST, &profile("new")).unwrap();

    let entry = stored(&setup.store, FIRST);
    assert_eq!(entry.value, Some(profile("new")));
    assert_eq!(entry.modified, 2_000);
    let listing = setup.store.raw_list::<Profile>(KIND).unwrap();
    assert_eq!(ids(&listing.entries), [FIRST]);
}

#[test]
fn an_entry_is_one_file_with_exactly_the_five_fields() {
    let setup = setup();

    setup.store.put(KIND, FIRST, &profile("pi")).unwrap();

    let file = on_disk(&setup.root, FIRST);
    assert_eq!(
        file,
        json!({
            "id": FIRST,
            "modified": 1_000,
            "device": setup.store.device(),
            "deleted": null,
            "value": {"name": "pi", "host": "pi.example", "port": 22}
        })
    );
    let fields: BTreeSet<&str> = file
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        fields,
        BTreeSet::from(["deleted", "device", "id", "modified", "value"])
    );
    let entry = format!("{KIND}/{FIRST}.json");
    assert_eq!(tree(&setup.root), ["device", KIND, entry.as_str()]);
}

#[test]
fn files_and_directories_are_the_users_alone() {
    let setup = setup();
    setup.store.put(KIND, FIRST, &profile("pi")).unwrap();
    setup.store.put(KIND, SECOND, &profile("gone")).unwrap();
    setup.store.delete(KIND, SECOND).unwrap();

    assert_eq!(mode(&setup.root), 0o700);
    assert_eq!(mode(&setup.root.join("device")), 0o600);
    assert_eq!(mode(&setup.root.join(KIND)), 0o700);
    assert_eq!(mode(&entry_file(&setup.root, FIRST)), 0o600);
    // The deletion mark is a file like any other.
    assert_eq!(mode(&entry_file(&setup.root, SECOND)), 0o600);
}

#[test]
fn the_directory_is_made_with_the_ones_above_it() {
    let outer = tempfile::tempdir().unwrap();
    let root = outer.path().join("data").join("mimir-rs").join("store");

    Store::open(&root).unwrap();

    assert_eq!(mode(&root), 0o700);
    assert_eq!(tree(&root), ["device"]);
}

#[test]
fn a_directory_that_was_open_to_others_is_closed_to_them() {
    let outer = tempfile::tempdir().unwrap();
    std::fs::set_permissions(outer.path(), std::fs::Permissions::from_mode(0o755)).unwrap();

    Store::open(outer.path()).unwrap();

    assert_eq!(mode(outer.path()), 0o700);
}

#[test]
fn a_directory_others_could_write_in_is_refused_if_something_is_in_it() {
    // Finding L5 of the second review: the old check closed it and took
    // what someone else may have put in it for entries of its own.
    let outer = tempfile::tempdir().unwrap();
    std::fs::write(outer.path().join("planted"), b"").unwrap();
    std::fs::set_permissions(outer.path(), std::fs::Permissions::from_mode(0o777)).unwrap();

    assert!(matches!(
        Store::open(outer.path()),
        Err(StoreError::Io { .. })
    ));
    assert_eq!(mode(outer.path()), 0o777);
    std::fs::set_permissions(outer.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn a_file_in_place_of_the_directory_is_an_error() {
    let outer = tempfile::tempdir().unwrap();
    let path = outer.path().join("store");
    std::fs::write(&path, "not a directory").unwrap();

    let result = Store::open(&path);

    assert!(
        matches!(result, Err(StoreError::Io { .. })),
        "{:?}",
        result.err()
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "not a directory");
}

#[test]
fn the_device_id_is_made_once_and_kept() {
    let setup = setup();
    let device = setup.store.device().to_owned();
    assert!(is_id(&device), "{device:?}");
    let file = setup.root.join("device");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        format!("{device}\n")
    );

    let again = Store::open(&setup.root).unwrap();
    let once_more = Store::open(&setup.root).unwrap();

    assert_eq!(again.device(), device);
    assert_eq!(once_more.device(), device);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        format!("{device}\n")
    );
}

#[test]
fn two_directories_are_two_devices() {
    let one = setup();
    let other = setup();

    assert_ne!(one.store.device(), other.store.device());
}

#[test]
fn stores_opened_at_the_same_time_agree_on_the_device() {
    let outer = tempfile::tempdir().unwrap();
    let root = outer.path().join("store");

    let devices: Vec<String> = std::thread::scope(|scope| {
        let opening: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| Store::open(&root).unwrap().device().to_owned()))
            .collect();
        opening
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .collect()
    });

    assert!(is_id(&devices[0]), "{devices:?}");
    assert!(
        devices.iter().all(|device| *device == devices[0]),
        "{devices:?}"
    );
    // Whoever came too late left nothing behind.
    assert_eq!(tree(&root), ["device"]);
}

#[test]
fn a_damaged_device_file_is_an_error_and_stays_as_it_is() {
    let upper_case = format!("{}\n", "ABCDEF0123456789".repeat(2));
    let too_short = format!("{}\n", "0".repeat(31));
    let too_long = format!("{}\n", "0".repeat(33));
    let no_line_break = "0".repeat(32);
    let two_line_breaks = format!("{}\n\n", "0".repeat(32));
    let no_hex = format!("{}\n", "g".repeat(32));
    let much = "0".repeat(100_000);
    for damaged in [
        "",
        "\n",
        "laptop\n",
        upper_case.as_str(),
        too_short.as_str(),
        too_long.as_str(),
        no_line_break.as_str(),
        two_line_breaks.as_str(),
        no_hex.as_str(),
        much.as_str(),
    ] {
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("store");
        std::fs::create_dir(&root).unwrap();
        let file = root.join("device");
        std::fs::write(&file, damaged).unwrap();

        let result = Store::open(&root);

        let shown: String = damaged.chars().take(40).collect();
        assert!(
            matches!(&result, Err(StoreError::Damaged { path, .. }) if *path == file),
            "for {shown:?}: {:?}",
            result.err()
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), damaged);
        assert_eq!(tree(&root), ["device"]);
    }
}

#[test]
fn a_directory_in_place_of_the_device_file_is_an_error() {
    let outer = tempfile::tempdir().unwrap();
    let root = outer.path().join("store");
    std::fs::create_dir_all(root.join("device")).unwrap();

    let result = Store::open(&root);

    assert!(
        matches!(result, Err(StoreError::Damaged { .. })),
        "{:?}",
        result.err()
    );
    assert!(root.join("device").is_dir());
}

#[test]
fn new_ids_are_32_hex_characters_and_differ() {
    let made: Vec<String> = (0..64).map(|_| Store::new_id().unwrap()).collect();

    for id in &made {
        assert!(is_id(id), "{id:?}");
    }
    let different: BTreeSet<&String> = made.iter().collect();
    assert_eq!(different.len(), made.len(), "{made:?}");
}

#[test]
fn a_new_id_names_an_entry() {
    let setup = setup();
    let id = Store::new_id().unwrap();

    setup.store.put(KIND, &id, &profile("pi")).unwrap();

    assert_eq!(stored(&setup.store, &id).value, Some(profile("pi")));
}

#[test]
fn entries_are_listed_in_the_order_of_their_ids() {
    let setup = setup();
    for id in [THIRD, FIRST, SECOND] {
        setup.store.put(KIND, id, &profile(id)).unwrap();
    }

    let listing = setup.store.raw_list::<Profile>(KIND).unwrap();

    assert_eq!(ids(&listing.entries), [FIRST, SECOND, THIRD]);
    assert_eq!(listing.entries[2].value, Some(profile(THIRD)));
    assert!(listing.damaged.is_empty(), "{:?}", listing.damaged);
}

#[test]
fn every_kind_has_its_own_entries() {
    let setup = setup();
    setup.store.put("profiles", FIRST, &profile("one")).unwrap();
    setup.store.put("notes", FIRST, &profile("two")).unwrap();
    setup.store.put("notes", SECOND, &profile("three")).unwrap();

    let profiles = setup.store.raw_list::<Profile>("profiles").unwrap();
    let notes = setup.store.raw_list::<Profile>("notes").unwrap();

    assert_eq!(ids(&profiles.entries), [FIRST]);
    assert_eq!(profiles.entries[0].value, Some(profile("one")));
    assert_eq!(ids(&notes.entries), [FIRST, SECOND]);
    assert_eq!(notes.entries[0].value, Some(profile("two")));
}

#[test]
fn a_kind_nobody_wrote_is_empty_and_reading_it_makes_nothing() {
    let setup = setup();

    let listing = setup.store.raw_list::<Profile>(KIND).unwrap();

    assert!(listing.entries.is_empty());
    assert!(listing.damaged.is_empty());
    assert_eq!(setup.store.raw_get::<Profile>(KIND, FIRST).unwrap(), None);
    assert_eq!(tree(&setup.root), ["device"]);
}

#[test]
fn a_damaged_file_is_reported_and_does_not_hide_the_good_ones() {
    let setup = setup();
    setup.store.put(KIND, FIRST, &profile("one")).unwrap();
    setup.store.put(KIND, THIRD, &profile("three")).unwrap();
    let whole = on_disk(&setup.root, FIRST);
    let entire = changed(&whole, |_| {});
    let file = entry_file(&setup.root, SECOND);

    let damaged_ones = [
        ("an empty file", String::new()),
        ("no JSON", "not json".to_owned()),
        ("half of an entry", entire[..entire.len() / 2].to_owned()),
        ("two entries in one file", format!("{entire}{entire}")),
        ("a JSON list", "[]".to_owned()),
        ("a JSON text", "\"an entry\"".to_owned()),
        (
            "the id of another entry inside",
            changed(&whole, |entry| entry["id"] = json!(FIRST)),
        ),
        (
            "an id that is a number",
            changed(&whole, |entry| entry["id"] = json!(2)),
        ),
        (
            "a field no entry has",
            changed(&whole, |entry| entry["more"] = json!(1)),
        ),
        ("no id", changed(&whole, |entry| without(entry, "id"))),
        (
            "no time of the change",
            changed(&whole, |entry| without(entry, "modified")),
        ),
        (
            "no device",
            changed(&whole, |entry| without(entry, "device")),
        ),
        (
            "no word on deletion",
            changed(&whole, |entry| without(entry, "deleted")),
        ),
        ("no value", changed(&whole, |entry| without(entry, "value"))),
        (
            "a time that is a text",
            changed(&whole, |entry| entry["modified"] = json!("yesterday")),
        ),
        (
            "a time before the epoch",
            changed(&whole, |entry| entry["modified"] = json!(-1)),
        ),
        (
            "a time that is a fraction",
            changed(&whole, |entry| entry["modified"] = json!(1.5)),
        ),
        (
            "a device that is a name",
            changed(&whole, |entry| entry["device"] = json!("laptop")),
        ),
        (
            "a device in upper case",
            changed(&whole, |entry| {
                entry["device"] = json!("ABCDEF0123456789ABCDEF0123456789");
            }),
        ),
        (
            "a deletion that is a text",
            changed(&whole, |entry| entry["deleted"] = json!("yes")),
        ),
        (
            "a deletion that is true",
            changed(&whole, |entry| entry["deleted"] = json!(true)),
        ),
        (
            "a value that is a text",
            changed(&whole, |entry| entry["value"] = json!("pi")),
        ),
        (
            "a value that is a list",
            changed(&whole, |entry| entry["value"] = json!([1, 2])),
        ),
        (
            "a value that lacks a field",
            changed(&whole, |entry| entry["value"] = json!({"name": "pi"})),
        ),
        (
            "a value with a field too many",
            changed(&whole, |entry| entry["value"]["more"] = json!(1)),
        ),
        (
            "a value with a port that is a text",
            changed(&whole, |entry| entry["value"]["port"] = json!("ssh")),
        ),
        (
            "a deletion mark with a value",
            changed(&whole, |entry| entry["deleted"] = json!(5)),
        ),
        (
            "neither a value nor a deletion mark",
            changed(&whole, |entry| entry["value"] = Value::Null),
        ),
    ];
    for (what, content) in damaged_ones {
        std::fs::write(&file, content).unwrap();

        let listing = setup.store.raw_list::<Profile>(KIND).unwrap();
        let got = setup.store.raw_get::<Profile>(KIND, SECOND);

        assert_eq!(ids(&listing.entries), [FIRST, THIRD], "with {what}");
        assert_eq!(
            listing.damaged.len(),
            1,
            "with {what}: {:?}",
            listing.damaged
        );
        assert_eq!(listing.damaged[0].file, file, "with {what}");
        assert!(!listing.damaged[0].reason.is_empty(), "with {what}");
        assert!(
            matches!(&got, Err(StoreError::Damaged { path, .. }) if *path == file),
            "with {what}: {got:?}"
        );
    }

    // Bytes that are no text at all.
    std::fs::write(&file, [0xff, 0xfe, b'{', 0x00]).unwrap();
    let listing = setup.store.raw_list::<Profile>(KIND).unwrap();
    assert_eq!(ids(&listing.entries), [FIRST, THIRD]);
    assert_eq!(listing.damaged.len(), 1);

    // The whole entry, for comparison: the table above is about its
    // changes, not about the file it starts from.
    std::fs::write(&file, &entire).unwrap();
    let listing = setup.store.raw_list::<Profile>(KIND).unwrap();
    assert_eq!(ids(&listing.entries), [FIRST, SECOND, THIRD]);
    assert!(listing.damaged.is_empty(), "{:?}", listing.damaged);
}

#[test]
fn a_file_over_one_mebibyte_is_damaged_and_one_at_the_limit_is_read() {
    let setup = setup();
    setup.store.put(KIND, FIRST, &profile("one")).unwrap();
    setup.store.put(KIND, SECOND, &profile("two")).unwrap();
    let file = entry_file(&setup.root, FIRST);
    // The same entry with blanks behind it: still JSON, only longer.
    let mut content = std::fs::read(&file).unwrap();
    content.resize(MAX_ENTRY_BYTES, b' ');
    std::fs::write(&file, &content).unwrap();
    assert_eq!(stored(&setup.store, FIRST).value, Some(profile("one")));

    content.push(b' ');
    std::fs::write(&file, &content).unwrap();

    let got = setup.store.raw_get::<Profile>(KIND, FIRST);
    assert!(
        matches!(&got, Err(StoreError::Damaged { path, .. }) if *path == file),
        "{got:?}"
    );
    let listing = setup.store.raw_list::<Profile>(KIND).unwrap();
    assert_eq!(ids(&listing.entries), [SECOND]);
    assert_eq!(listing.damaged.len(), 1, "{:?}", listing.damaged);
    assert_eq!(listing.damaged[0].file, file);
}

#[test]
fn a_directory_in_place_of_an_entry_is_damaged() {
    let setup = setup();
    setup.store.put(KIND, FIRST, &profile("one")).unwrap();
    let file = entry_file(&setup.root, SECOND);
    std::fs::create_dir(&file).unwrap();

    let listing = setup.store.raw_list::<Profile>(KIND).unwrap();
    let got = setup.store.raw_get::<Profile>(KIND, SECOND);

    assert_eq!(ids(&listing.entries), [FIRST]);
    assert_eq!(listing.damaged.len(), 1, "{:?}", listing.damaged);
    assert_eq!(listing.damaged[0].file, file);
    assert!(
        matches!(&got, Err(StoreError::Damaged { path, .. }) if *path == file),
        "{got:?}"
    );
}

#[test]
fn a_link_in_place_of_an_entry_is_not_followed() {
    let setup = setup();
    setup.store.put(KIND, FIRST, &profile("one")).unwrap();
    // A whole entry for the second id, but outside of the store.
    let outside = setup.outer.path().join("outside.json");
    std::fs::write(&outside, changed(&on_disk(&setup.root, FIRST), |_| {})).unwrap();
    let file = entry_file(&setup.root, SECOND);
    std::os::unix::fs::symlink(&outside, &file).unwrap();

    let listing = setup.store.raw_list::<Profile>(KIND).unwrap();
    let got = setup.store.raw_get::<Profile>(KIND, SECOND);

    assert_eq!(ids(&listing.entries), [FIRST]);
    assert_eq!(listing.damaged.len(), 1, "{:?}", listing.damaged);
    assert_eq!(listing.damaged[0].file, file);
    assert!(matches!(got, Err(StoreError::Damaged { .. })), "{got:?}");
}

#[test]
fn a_json_file_whose_name_is_no_id_is_damaged() {
    let setup = setup();
    setup.store.put(KIND, FIRST, &profile("one")).unwrap();
    let directory = setup.root.join(KIND);
    let whole = std::fs::read(entry_file(&setup.root, FIRST)).unwrap();
    let upper_case = format!("{}.json", "ABCDEF0123456789".repeat(2));
    let too_short = format!("{}.json", "0".repeat(31));
    let names = [
        ".json",
        "notes.json",
        upper_case.as_str(),
        too_short.as_str(),
    ];
    for name in names {
        std::fs::write(directory.join(name), &whole).unwrap();
    }

    let listing = setup.store.raw_list::<Profile>(KIND).unwrap();

    assert_eq!(ids(&listing.entries), [FIRST]);
    let mut expected: Vec<PathBuf> = names.iter().map(|name| directory.join(name)).collect();
    expected.sort();
    let reported: Vec<PathBuf> = listing
        .damaged
        .iter()
        .map(|damaged| damaged.file.clone())
        .collect();
    assert_eq!(reported, expected);
}

#[test]
fn what_an_interrupted_write_left_is_no_entry() {
    let setup = setup();
    setup.store.put(KIND, FIRST, &profile("one")).unwrap();
    let directory = setup.root.join(KIND);
    let whole = std::fs::read(entry_file(&setup.root, FIRST)).unwrap();
    // The files beside, as a write leaves them that ended before the
    // rename: whole, half and empty.
    let beside = [
        (format!("{FIRST}.json.{SECOND}.new"), &whole[..]),
        (format!("{SECOND}.json.{THIRD}.new"), &whole[..]),
        (
            format!("{SECOND}.json.{FIRST}.new"),
            &whole[..whole.len() / 2],
        ),
        (format!("{THIRD}.json.{FIRST}.new"), &whole[..0]),
    ];
    for (name, content) in &beside {
        std::fs::write(directory.join(name), content).unwrap();
    }
    // And what else may lie in the directory.
    std::fs::write(directory.join("README"), "not an entry").unwrap();
    std::fs::write(directory.join(format!("{SECOND}.JSON")), &whole).unwrap();
    std::fs::write(directory.join(format!("{SECOND}.json~")), &whole).unwrap();
    std::fs::write(directory.join(SECOND), &whole).unwrap();
    std::fs::create_dir(directory.join("backup")).unwrap();

    let listing = setup.store.raw_list::<Profile>(KIND).unwrap();

    assert_eq!(ids(&listing.entries), [FIRST]);
    assert!(listing.damaged.is_empty(), "{:?}", listing.damaged);
    assert_eq!(setup.store.raw_get::<Profile>(KIND, SECOND).unwrap(), None);
    assert_eq!(setup.store.raw_get::<Profile>(KIND, THIRD).unwrap(), None);
    // The store still writes beside them.
    setup.store.put(KIND, SECOND, &profile("two")).unwrap();
    assert_eq!(stored(&setup.store, SECOND).value, Some(profile("two")));
}

#[test]
fn a_write_leaves_nothing_beside_the_entry() {
    let setup = setup();

    setup.store.put(KIND, FIRST, &profile("one")).unwrap();
    setup.store.put(KIND, FIRST, &profile("two")).unwrap();
    setup.store.delete(KIND, FIRST).unwrap();
    setup.store.put(KIND, FIRST, &profile("three")).unwrap();

    let entry = format!("{KIND}/{FIRST}.json");
    assert_eq!(tree(&setup.root), ["device", KIND, entry.as_str()]);
}

#[test]
fn deleting_leaves_a_mark_with_the_time_and_the_device_and_drops_the_value() {
    let setup = setup();
    setup.store.put(KIND, FIRST, &profile("one")).unwrap();
    setup.now.store(2_000, Ordering::SeqCst);

    let deleted = setup.store.delete(KIND, FIRST).unwrap();

    assert!(deleted);
    assert_eq!(
        stored(&setup.store, FIRST),
        Entry {
            id: FIRST.to_owned(),
            modified: 2_000,
            device: setup.store.device().to_owned(),
            deleted: Some(2_000),
            value: None,
        }
    );
    assert_eq!(
        on_disk(&setup.root, FIRST),
        json!({
            "id": FIRST,
            "modified": 2_000,
            "device": setup.store.device(),
            "deleted": 2_000,
            "value": null
        })
    );
    // Nothing of the value is left in the file.
    let text = std::fs::read_to_string(entry_file(&setup.root, FIRST)).unwrap();
    assert!(!text.contains("one.example"), "{text}");
}

#[test]
fn a_deleted_entry_is_still_listed_but_not_live() {
    let setup = setup();
    setup.store.put(KIND, FIRST, &profile("one")).unwrap();
    setup.store.put(KIND, SECOND, &profile("two")).unwrap();
    setup.store.put(KIND, THIRD, &profile("three")).unwrap();

    setup.store.delete(KIND, SECOND).unwrap();

    let listing = setup.store.raw_list::<Profile>(KIND).unwrap();
    assert_eq!(ids(&listing.entries), [FIRST, SECOND, THIRD]);
    assert_eq!(listing.entries[1].deleted, Some(1_000));
    assert_eq!(listing.entries[1].value, None);
    let live: Vec<&str> = listing.live().map(|entry| entry.id.as_str()).collect();
    assert_eq!(live, [FIRST, THIRD]);
}

#[test]
fn putting_after_deleting_revives_the_entry() {
    let setup = setup();
    setup.store.put(KIND, FIRST, &profile("one")).unwrap();
    setup.now.store(2_000, Ordering::SeqCst);
    setup.store.delete(KIND, FIRST).unwrap();
    setup.now.store(3_000, Ordering::SeqCst);

    let written = setup.store.put(KIND, FIRST, &profile("again")).unwrap();

    assert_eq!(written.deleted, None);
    assert_eq!(
        stored(&setup.store, FIRST),
        Entry {
            id: FIRST.to_owned(),
            modified: 3_000,
            device: setup.store.device().to_owned(),
            deleted: None,
            value: Some(profile("again")),
        }
    );
    let listing = setup.store.raw_list::<Profile>(KIND).unwrap();
    assert_eq!(listing.live().count(), 1);
}

#[test]
fn deleting_what_was_never_there_writes_nothing() {
    let setup = setup();

    let deleted = setup.store.delete(KIND, FIRST).unwrap();

    assert!(!deleted);
    assert_eq!(setup.store.raw_get::<Profile>(KIND, FIRST).unwrap(), None);
    assert_eq!(tree(&setup.root), ["device"]);
}

#[test]
fn deleting_what_is_deleted_keeps_the_first_mark() {
    let setup = setup();
    setup.store.put(KIND, FIRST, &profile("one")).unwrap();
    setup.now.store(2_000, Ordering::SeqCst);
    assert!(setup.store.delete(KIND, FIRST).unwrap());
    setup.now.store(3_000, Ordering::SeqCst);

    let deleted = setup.store.delete(KIND, FIRST).unwrap();

    assert!(!deleted);
    let entry = stored(&setup.store, FIRST);
    assert_eq!(entry.deleted, Some(2_000));
    assert_eq!(entry.modified, 2_000);
}

#[test]
fn deleting_a_damaged_entry_puts_the_mark_in_its_place() {
    let setup = setup();
    setup.store.put(KIND, FIRST, &profile("one")).unwrap();
    std::fs::write(entry_file(&setup.root, FIRST), "not json").unwrap();
    setup.now.store(2_000, Ordering::SeqCst);

    let deleted = setup.store.delete(KIND, FIRST).unwrap();

    assert!(deleted);
    let entry = stored(&setup.store, FIRST);
    assert_eq!(entry.deleted, Some(2_000));
    assert_eq!(entry.value, None);
    let listing = setup.store.raw_list::<Profile>(KIND).unwrap();
    assert!(listing.damaged.is_empty(), "{:?}", listing.damaged);
}

#[test]
fn the_device_that_changed_an_entry_last_is_named_in_it() {
    let here = setup();
    let there = setup();
    there.store.put(KIND, FIRST, &profile("one")).unwrap();
    there.store.put(KIND, SECOND, &profile("two")).unwrap();
    // As a sync between the two devices would bring the entries over.
    std::fs::create_dir(here.root.join(KIND)).unwrap();
    for id in [FIRST, SECOND] {
        std::fs::copy(entry_file(&there.root, id), entry_file(&here.root, id)).unwrap();
    }
    assert_eq!(stored(&here.store, FIRST).device, there.store.device());
    assert_eq!(stored(&here.store, FIRST).value, Some(profile("one")));

    here.store.delete(KIND, FIRST).unwrap();
    here.store.put(KIND, SECOND, &profile("changed")).unwrap();

    assert_eq!(stored(&here.store, FIRST).device, here.store.device());
    assert_eq!(stored(&here.store, SECOND).device, here.store.device());
    // The other device has its own files and knows nothing of this yet.
    assert_eq!(stored(&there.store, FIRST).deleted, None);
}

#[test]
fn the_clock_gives_the_time_of_every_change() {
    let setup = setup();
    setup.now.store(5, Ordering::SeqCst);
    assert_eq!(
        setup
            .store
            .put(KIND, FIRST, &profile("one"))
            .unwrap()
            .modified,
        5
    );

    setup.now.store(7, Ordering::SeqCst);
    setup.store.put(KIND, FIRST, &profile("two")).unwrap();
    assert_eq!(stored(&setup.store, FIRST).modified, 7);

    setup.now.store(9, Ordering::SeqCst);
    setup.store.delete(KIND, FIRST).unwrap();
    let entry = stored(&setup.store, FIRST);
    assert_eq!((entry.modified, entry.deleted), (9, Some(9)));

    // The store does not know better than its clock, also when the clock
    // was set back.
    setup.now.store(4, Ordering::SeqCst);
    setup.store.put(KIND, FIRST, &profile("three")).unwrap();
    assert_eq!(stored(&setup.store, FIRST).modified, 4);
}

#[test]
fn without_a_clock_of_the_callers_the_time_of_day_is_used() {
    let outer = tempfile::tempdir().unwrap();
    let store = Store::open(&outer.path().join("store")).unwrap();
    let time_of_day = || {
        let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        u64::try_from(since.as_millis()).unwrap()
    };

    let before = time_of_day();
    let written = store.put(KIND, FIRST, &profile("one")).unwrap();
    let after = time_of_day();

    assert!(
        (before..=after).contains(&written.modified),
        "{before} <= {} <= {after}",
        written.modified
    );
}

#[test]
fn a_kind_of_the_documented_form_is_taken() {
    let setup = setup();
    let longest = "k".repeat(32);

    for kind in [
        "a",
        "z9",
        "ssh_profiles",
        "approval_rules_2",
        "a_",
        longest.as_str(),
    ] {
        let written = setup.store.put(kind, FIRST, &profile("one"));
        assert!(written.is_ok(), "{kind:?}: {:?}", written.err());
        let listing = setup.store.raw_list::<Profile>(kind).unwrap();
        assert_eq!(ids(&listing.entries), [FIRST], "{kind:?}");
    }
}

#[test]
fn a_kind_that_is_no_kind_never_touches_the_disk() {
    let setup = setup();
    let mut kinds: Vec<String> = [
        "",
        ".",
        "..",
        "../outside",
        "../../outside",
        "..\\outside",
        "/",
        "/tmp",
        "/tmp/outside",
        "a/b",
        "a/../b",
        "profiles/",
        "profiles/.",
        "./profiles",
        "~",
        "a\0b",
        "\0",
        "profiles\0",
        "Profiles",
        "PROFILES",
        "pROFILES",
        "1profiles",
        "_profiles",
        "-profiles",
        "pro-files",
        "pro.files",
        "profiles.json",
        "pro files",
        " profiles",
        "profiles ",
        "profiles\n",
        "\nprofiles",
        "pr\u{f6}files",
        "\u{43f}\u{440}\u{43e}\u{444}\u{438}\u{43b}\u{438}",
        "profiles\u{200b}",
        // The file with the id of the device has this name.
        "device",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    kinds.push("a".repeat(33));
    kinds.push("a".repeat(100_000));
    kinds.push(format!("{}/x", "a".repeat(30)));

    for kind in &kinds {
        let shown: String = kind.chars().take(40).collect();
        assert!(
            matches!(
                setup.store.put(kind, FIRST, &profile("one")),
                Err(StoreError::InvalidKind)
            ),
            "put with {shown:?}"
        );
        assert!(
            matches!(
                setup.store.raw_get::<Profile>(kind, FIRST),
                Err(StoreError::InvalidKind)
            ),
            "get with {shown:?}"
        );
        assert!(
            matches!(
                setup.store.delete(kind, FIRST),
                Err(StoreError::InvalidKind)
            ),
            "delete with {shown:?}"
        );
        assert!(
            matches!(
                setup.store.raw_list::<Profile>(kind),
                Err(StoreError::InvalidKind)
            ),
            "list with {shown:?}"
        );
    }

    // Nothing in the store, and nothing beside it either.
    assert_eq!(tree(setup.outer.path()), ["store", "store/device"]);
}

#[test]
fn an_id_that_is_no_id_never_touches_the_disk() {
    let setup = setup();
    let mut not_ids: Vec<String> = ["", ".", "..", "/", "1", "device", "../device", "not an id"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    // Of the right length, with one thing wrong.
    not_ids.push(format!("../{}", "0".repeat(29)));
    not_ids.push(format!("{}/", "0".repeat(31)));
    not_ids.push(format!("/{}", "0".repeat(31)));
    not_ids.push(format!("{}\0", "0".repeat(31)));
    not_ids.push(format!("{}\n", "0".repeat(31)));
    not_ids.push(format!("{} ", "0".repeat(31)));
    not_ids.push(format!("{}.", "0".repeat(31)));
    not_ids.push(format!("{}g", "0".repeat(31)));
    not_ids.push(format!("{}A", "0".repeat(31)));
    not_ids.push(format!("{}\u{e9}", "0".repeat(30)));
    not_ids.push(format!("{}\u{663}", "0".repeat(30)));
    not_ids.push("ABCDEF0123456789".repeat(2));
    not_ids.push(".".repeat(32));
    // Of another length.
    not_ids.push("0".repeat(31));
    not_ids.push("0".repeat(33));
    not_ids.push("0".repeat(64));
    not_ids.push("0".repeat(100_000));
    not_ids.push(format!("{FIRST}.json"));
    not_ids.push(format!("{FIRST}\0"));
    not_ids.push(format!("{FIRST}/../{SECOND}"));

    for id in &not_ids {
        let shown: String = id.chars().take(40).collect();
        assert!(
            matches!(
                setup.store.put(KIND, id, &profile("one")),
                Err(StoreError::InvalidId)
            ),
            "put with {shown:?}"
        );
        assert!(
            matches!(
                setup.store.raw_get::<Profile>(KIND, id),
                Err(StoreError::InvalidId)
            ),
            "get with {shown:?}"
        );
        assert!(
            matches!(setup.store.delete(KIND, id), Err(StoreError::InvalidId)),
            "delete with {shown:?}"
        );
    }

    assert_eq!(tree(setup.outer.path()), ["store", "store/device"]);
}

#[test]
fn a_value_that_is_no_json_object_is_refused_and_nothing_is_written() {
    let setup = setup();

    let text = setup.store.put(KIND, FIRST, &"pi".to_owned());
    let number = setup.store.put(KIND, FIRST, &22_u16);
    let list = setup.store.put(KIND, FIRST, &vec![profile("one")]);
    // Written as `null`, which in a file is the sign of a deleted entry.
    let nothing = setup.store.put(KIND, FIRST, &None::<Profile>);

    assert!(
        matches!(text, Err(StoreError::InvalidValue { .. })),
        "{text:?}"
    );
    assert!(
        matches!(number, Err(StoreError::InvalidValue { .. })),
        "{number:?}"
    );
    assert!(
        matches!(list, Err(StoreError::InvalidValue { .. })),
        "{list:?}"
    );
    assert!(
        matches!(nothing, Err(StoreError::InvalidValue { .. })),
        "{nothing:?}"
    );
    assert_eq!(tree(&setup.root), ["device"]);
}

#[test]
fn a_value_too_large_for_an_entry_is_refused_and_the_old_one_stays() {
    let setup = setup();
    setup.store.put(KIND, FIRST, &profile("one")).unwrap();
    let large = Profile {
        name: "x".repeat(MAX_ENTRY_BYTES),
        ..profile("large")
    };

    let result = setup.store.put(KIND, FIRST, &large);

    assert!(
        matches!(result, Err(StoreError::InvalidValue { .. })),
        "the large value was taken"
    );
    assert_eq!(stored(&setup.store, FIRST).value, Some(profile("one")));
    let entry = format!("{KIND}/{FIRST}.json");
    assert_eq!(tree(&setup.root), ["device", KIND, entry.as_str()]);
}

#[test]
fn a_value_can_be_read_in_every_form_it_has() {
    let setup = setup();
    setup.store.put(KIND, FIRST, &profile("one")).unwrap();

    let as_json = setup.store.raw_get::<Value>(KIND, FIRST).unwrap().unwrap();
    let as_numbers = setup.store.raw_get::<BTreeMap<String, u32>>(KIND, FIRST);

    assert_eq!(
        as_json.value,
        Some(json!({"name": "one", "host": "one.example", "port": 22}))
    );
    // The name is no number: for whoever asks for numbers the entry is
    // damaged, for everyone else it is not.
    assert!(
        matches!(as_numbers, Err(StoreError::Damaged { .. })),
        "{as_numbers:?}"
    );
    assert_eq!(stored(&setup.store, FIRST).value, Some(profile("one")));
}

#[test]
fn a_second_store_on_the_same_directory_sees_what_the_first_wrote() {
    let setup = setup();
    let second = Store::open(&setup.root).unwrap();
    assert_eq!(second.device(), setup.store.device());
    assert!(second.raw_list::<Profile>(KIND).unwrap().entries.is_empty());

    setup.store.put(KIND, FIRST, &profile("one")).unwrap();
    assert_eq!(stored(&second, FIRST).value, Some(profile("one")));

    second.put(KIND, FIRST, &profile("two")).unwrap();
    assert_eq!(stored(&setup.store, FIRST).value, Some(profile("two")));

    second.delete(KIND, FIRST).unwrap();
    let listing = setup.store.raw_list::<Profile>(KIND).unwrap();
    assert_eq!(ids(&listing.entries), [FIRST]);
    assert_eq!(listing.live().count(), 0);

    // Nothing is remembered: a change made by hand is seen as well.
    std::fs::remove_file(entry_file(&setup.root, FIRST)).unwrap();
    assert_eq!(setup.store.raw_get::<Profile>(KIND, FIRST).unwrap(), None);
    assert!(second.raw_list::<Profile>(KIND).unwrap().entries.is_empty());
}

#[test]
fn writers_at_the_same_time_leave_one_whole_entry() {
    let setup = setup();
    let other = Store::open(&setup.root).unwrap();
    setup.store.put(KIND, FIRST, &profile("start")).unwrap();

    std::thread::scope(|scope| {
        for (writer, store) in [&setup.store, &other].into_iter().enumerate() {
            scope.spawn(move || {
                for round in 0..10 {
                    let name = format!("writer-{writer}-round-{round}");
                    store.put(KIND, FIRST, &profile(&name)).unwrap();
                }
            });
        }
        // A reader in between never sees half an entry.
        scope.spawn(|| {
            for _ in 0..100 {
                let entry = setup
                    .store
                    .raw_get::<Profile>(KIND, FIRST)
                    .expect("a whole entry");
                assert!(entry.is_some_and(|entry| entry.value.is_some()));
            }
        });
    });

    let last = stored(&setup.store, FIRST).value.expect("a live entry");
    assert!(
        last.name == "writer-0-round-9" || last.name == "writer-1-round-9",
        "{last:?}"
    );
    let listing = setup.store.raw_list::<Profile>(KIND).unwrap();
    assert!(listing.damaged.is_empty(), "{:?}", listing.damaged);
    let entry = format!("{KIND}/{FIRST}.json");
    assert_eq!(tree(&setup.root), ["device", KIND, entry.as_str()]);
}

#[test]
fn no_error_shows_what_is_in_a_file() {
    const SECRET: &str = "hunter2-do-not-show";
    let setup = setup();
    setup.store.put(KIND, FIRST, &profile("one")).unwrap();
    let whole = on_disk(&setup.root, FIRST);
    let file = entry_file(&setup.root, SECOND);

    let contents = [
        SECRET.to_owned(),
        format!("{{\"{SECRET}\": 1"),
        format!("{{\"id\": \"{SECOND}\", \"value\": \"{SECRET}"),
        format!("\"{SECRET}\""),
        format!("[\"{SECRET}\"]"),
        changed(&whole, |entry| entry["id"] = json!(SECRET)),
        changed(&whole, |entry| entry[SECRET] = json!(1)),
        changed(&whole, |entry| entry["more"] = json!(SECRET)),
        changed(&whole, |entry| entry["modified"] = json!(SECRET)),
        changed(&whole, |entry| entry["device"] = json!(SECRET)),
        changed(&whole, |entry| entry["deleted"] = json!(SECRET)),
        changed(&whole, |entry| entry["value"] = json!(SECRET)),
        changed(&whole, |entry| entry["value"]["port"] = json!(SECRET)),
        changed(&whole, |entry| entry["value"][SECRET] = json!(1)),
        changed(&whole, |entry| {
            without(entry, "deleted");
            entry["value"]["name"] = json!(SECRET);
        }),
        changed(&whole, |entry| {
            entry["deleted"] = json!(5);
            entry["value"]["name"] = json!(SECRET);
        }),
    ];
    for content in contents {
        std::fs::write(&file, &content).unwrap();

        let error = setup
            .store
            .raw_get::<Profile>(KIND, SECOND)
            .expect_err("the file is damaged");
        let listing = setup.store.raw_list::<Profile>(KIND).unwrap();

        let shown = format!("{error} | {error:?}");
        assert!(!shown.contains(SECRET), "{shown}");
        assert!(
            error.to_string().contains(&format!("{SECOND}.json")),
            "{error}"
        );
        assert_eq!(listing.damaged.len(), 1, "for {content}");
        let reason = &listing.damaged[0].reason;
        assert!(!reason.contains(SECRET), "{reason}");
    }

    // The same for the file with the id of the device.
    let root = setup.outer.path().join("other");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("device"), SECRET).unwrap();
    let error = Store::open(&root).expect_err("the device file holds no id");
    let shown = format!("{error} | {error:?}");
    assert!(!shown.contains(SECRET), "{shown}");
    assert!(shown.contains("device"), "{shown}");
}

/// Finding S5: deletion marks were kept for good, one for every session
/// that ever was.
#[test]
fn an_old_deletion_mark_of_this_device_goes_and_everything_else_stays() {
    const AGE: u64 = 1_000;
    let setup = setup();
    let at = |now: u64| setup.now.store(now, Ordering::SeqCst);
    // Deleted long ago, deleted lately, and never deleted.
    for id in [FIRST, SECOND, THIRD] {
        setup.store.put(KIND, id, &profile("pi")).unwrap();
    }
    at(2_000);
    setup.store.delete(KIND, FIRST).unwrap();
    at(5_000);
    setup.store.delete(KIND, SECOND).unwrap();
    // A mark of another device, as a sync would bring it, a mark from the
    // future, and a file that is no entry.
    let theirs = "000000000000000000000000000000d1";
    let ahead = "000000000000000000000000000000d2";
    let mark = |id: &str, device: &str, time: u64| {
        json!({"id": id, "modified": time, "device": device, "deleted": time, "value": null})
            .to_string()
    };
    let other = "ffffffffffffffffffffffffffffffff";
    std::fs::write(entry_file(&setup.root, theirs), mark(theirs, other, 1)).unwrap();
    let own = setup.store.device();
    std::fs::write(entry_file(&setup.root, ahead), mark(ahead, own, 9_000)).unwrap();
    let damaged = "000000000000000000000000000000d3";
    std::fs::write(entry_file(&setup.root, damaged), "{").unwrap();

    at(5_500);
    assert_eq!(setup.store.purge_marks(KIND, AGE).unwrap(), 1);

    assert!(!entry_file(&setup.root, FIRST).exists());
    for stays in [SECOND, THIRD, theirs, ahead, damaged] {
        assert!(entry_file(&setup.root, stays).exists(), "{stays}");
    }
    let listing = setup.store.raw_list::<Profile>(KIND).unwrap();
    assert_eq!(listing.live().count(), 1);
    // Once more there is nothing to do, nor for a kind nobody wrote.
    assert_eq!(setup.store.purge_marks(KIND, AGE).unwrap(), 0);
    assert_eq!(setup.store.purge_marks("nothing", AGE).unwrap(), 0);
}
