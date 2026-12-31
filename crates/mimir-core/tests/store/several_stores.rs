//! More than one store on a directory, and what errors say.

use super::*;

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
    mimir_testkit::private::create_dir_all(&root);
    std::fs::write(root.join("device"), SECRET).unwrap();
    let error = Store::open(&root).expect_err("the device file holds no id");
    let shown = format!("{error} | {error:?}");
    assert!(!shown.contains(SECRET), "{shown}");
    assert!(shown.contains("device"), "{shown}");
}
