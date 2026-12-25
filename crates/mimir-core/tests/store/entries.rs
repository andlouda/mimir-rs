//! An entry: what is put, its id, its time and its device.

use super::*;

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
