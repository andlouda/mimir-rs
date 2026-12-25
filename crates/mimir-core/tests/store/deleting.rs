//! Deleting leaves a mark.

use super::*;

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
