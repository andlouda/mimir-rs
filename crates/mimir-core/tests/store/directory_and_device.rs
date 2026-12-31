//! The directory of the store and the device it names.

use super::*;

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
        mimir_testkit::private::create_dir_all(&root);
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
    mimir_testkit::private::create_dir_all(&root.join("device"));

    let result = Store::open(&root);

    assert!(
        matches!(result, Err(StoreError::Damaged { .. })),
        "{:?}",
        result.err()
    );
    assert!(root.join("device").is_dir());
}
