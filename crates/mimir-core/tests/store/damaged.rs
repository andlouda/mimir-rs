//! Damaged files are told and hide nothing.

use super::*;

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
