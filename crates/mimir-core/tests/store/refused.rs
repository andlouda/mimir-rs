//! Kinds, ids and values that are refused.

use super::*;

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
