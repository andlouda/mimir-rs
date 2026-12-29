//! What a run was started with (`docs/SPEC.md`, "Womit dieser Lauf
//! gestartet wurde"; finding T5 of the audit of 25 December 2026): what
//! shuts the vault, what the programs Mimir starts do not inherit, what
//! Mimir's own window does not load, and what the settings page says.

use std::path::PathBuf;

use mimir_ui::started_with::{
    plan, rows, shown_value, Owner, Row, Standing, StartEnvironment, StartedWith, VaultShut,
    CODE_LOADERS, MAX_SHOWN_CHARS, NOT_INHERITED, NO_IMPLICIT_LAYERS, NO_LAYERS, SHOWN,
    VULKAN_LAYERS_DISABLE, VULKAN_LAYER_REQUESTS,
};

/// The environment in the form the kernel keeps it in.
fn block(variables: &[(&str, &str)]) -> Vec<u8> {
    let mut block = Vec::new();
    for (name, value) in variables {
        block.extend_from_slice(name.as_bytes());
        block.push(b'=');
        block.extend_from_slice(value.as_bytes());
        block.push(0);
    }
    block
}

fn started(variables: &[(&str, &str)]) -> StartEnvironment {
    StartEnvironment::from_block(&block(variables))
}

fn looked_up(
    variables: &'static [(&'static str, &'static str)],
) -> impl Fn(&str) -> Option<String> {
    move |name| {
        variables
            .iter()
            .find(|(known, _)| *known == name)
            .map(|(_, value)| (*value).to_owned())
    }
}

/// Fails if `StartEnvironment::vault_shut` in `src/started_with.rs` stops
/// looking at `CODE_LOADERS`, or takes an empty value for a library.
#[test]
fn a_start_with_a_library_to_load_shuts_the_vault_and_names_the_variable() {
    let plain = started(&[("HOME", "/home/u"), ("PATH", "/usr/bin:/bin")]);
    assert!(plain.is_known());
    assert_eq!(plain.vault_shut(), None);

    let preloaded = started(&[("HOME", "/home/u"), ("LD_PRELOAD", "/home/u/.cache/x.so")]);
    assert_eq!(
        preloaded.vault_shut(),
        Some(VaultShut::CodeLoaded(vec!["LD_PRELOAD"]))
    );
    let audited = started(&[("LD_AUDIT", "/tmp/a.so"), ("LD_PRELOAD", "/tmp/p.so")]);
    assert_eq!(
        audited.vault_shut(),
        Some(VaultShut::CodeLoaded(vec!["LD_PRELOAD", "LD_AUDIT"]))
    );
    // Set and empty loads nothing.
    let empty = started(&[
        ("LD_PRELOAD", ""),
        ("LD_AUDIT", ""),
        ("LD_LIBRARY_PATH", ""),
    ]);
    assert_eq!(empty.vault_shut(), None);
}

/// Finding NT-M1 of the review: a directory in `LD_LIBRARY_PATH` is
/// searched first for every library Mimir needs, so a file with the name
/// of one of them there is loaded like a library in `LD_PRELOAD`. The
/// vault opened in such a run.
///
/// Fails if `LD_LIBRARY_PATH` leaves `CODE_LOADERS` in
/// `src/started_with.rs`.
#[test]
fn a_start_with_a_place_to_look_for_libraries_first_shuts_the_vault_too() {
    let path = started(&[("HOME", "/home/u"), ("LD_LIBRARY_PATH", "/home/u/.cache/x")]);
    assert_eq!(
        path.vault_shut(),
        Some(VaultShut::CodeLoaded(vec!["LD_LIBRARY_PATH"]))
    );
    assert_eq!(started(&[("LD_LIBRARY_PATH", "")]).vault_shut(), None);
    // What shuts the vault is what is not inherited.
    assert_eq!(CODE_LOADERS, NOT_INHERITED);
}

/// Finding NT-M2 of the review: the dynamic linker takes the last entry of
/// a name, `getenv` the first. A start with `LD_PRELOAD=` followed by
/// `LD_PRELOAD=/home/u/x.so` loaded the library, opened the vault and
/// showed "empty".
///
/// Fails if `vault_shut` asks `value` (the first entry) again, or if
/// `rows` shows one entry of a doubled name only.
#[test]
fn a_name_that_stands_twice_is_judged_and_shown_by_every_entry() {
    rust_i18n::set_locale("en");
    for entries in [
        [("LD_PRELOAD", ""), ("LD_PRELOAD", "/home/u/x.so")],
        [("LD_PRELOAD", "/home/u/x.so"), ("LD_PRELOAD", "")],
    ] {
        let at_start = StartEnvironment::from_block(&block(&entries));
        assert_eq!(
            at_start.vault_shut(),
            Some(VaultShut::CodeLoaded(vec!["LD_PRELOAD"])),
            "{entries:?}"
        );
        assert_eq!(at_start.values("LD_PRELOAD").len(), 2);
        let gathered = StartedWith::gather(&at_start, None, Vec::new());
        let rows = rows(&gathered);
        let shown: Vec<&Row> = rows.iter().filter(|row| row.name == "LD_PRELOAD").collect();
        assert_eq!(shown.len(), 2, "{entries:?}");
        assert!(shown.iter().all(|row| row.standing == Standing::Warning));
        assert!(
            shown.iter().any(|row| row.value.contains("/home/u/x.so")),
            "{shown:?}"
        );
    }
    // Twice empty loads nothing, and is shown as doubled all the same.
    let empty = started(&[("LD_AUDIT", ""), ("LD_AUDIT", "")]);
    assert_eq!(empty.vault_shut(), None);
}

/// A failure locks: what cannot be read is not taken for "nothing loaded".
///
/// Fails if `StartEnvironment::default` or `read_from` call an unread
/// environment known, or if `vault_shut` stops asking `known`.
#[test]
fn an_environment_that_cannot_be_read_shuts_the_vault() {
    let place = tempfile::tempdir().unwrap();
    let missing = StartEnvironment::read_from(&place.path().join("not-there"));
    assert!(!missing.is_known());
    assert_eq!(missing.vault_shut(), Some(VaultShut::NotKnown));
    assert_eq!(
        StartEnvironment::default().vault_shut(),
        Some(VaultShut::NotKnown)
    );

    // A file of the kernel's form is read as it stands.
    let file = place.path().join("environ");
    std::fs::write(
        &file,
        block(&[("LD_PRELOAD", "/x.so"), ("HOME", "/home/u")]),
    )
    .unwrap();
    let read = StartEnvironment::read_from(&file);
    assert!(read.is_known());
    assert_eq!(read.value("HOME"), Some("/home/u"));
    assert_eq!(
        read.vault_shut(),
        Some(VaultShut::CodeLoaded(vec!["LD_PRELOAD"]))
    );
}

/// The kernel's form, read exactly: the first `=` ends the name, the first
/// variable of a name counts (as the C library reads it), and what is no
/// `NAME=value` is left out.
#[test]
fn the_environment_of_the_start_is_read_as_the_kernel_keeps_it() {
    let mut bytes = block(&[("A", "1=2"), ("EMPTY", ""), ("A", "second")]);
    bytes.extend_from_slice(b"no-equals-sign\0");
    bytes.extend_from_slice(b"TORN=without an end");
    let read = StartEnvironment::from_block(&bytes);
    assert_eq!(read.value("A"), Some("1=2"));
    assert_eq!(read.value("EMPTY"), Some(""));
    assert_eq!(read.value("no-equals-sign"), None);
    assert_eq!(read.value("TORN"), Some("without an end"));
    assert_eq!(read.value("MISSING"), None);
}

/// Fails if `plan` in `src/started_with.rs` leaves one of `NOT_INHERITED`
/// in Mimir's own environment: everything Mimir starts would inherit it.
#[test]
fn the_programs_mimir_starts_inherit_no_variable_of_the_dynamic_linker() {
    let plan = plan(looked_up(&[
        ("LD_PRELOAD", "/home/u/x.so"),
        ("LD_AUDIT", "/home/u/a.so"),
        ("LD_LIBRARY_PATH", "/home/u/lib"),
        ("HOME", "/home/u"),
    ]));
    for name in NOT_INHERITED {
        assert!(
            plan.own.contains(&(name.to_owned(), None::<String>)),
            "{name} is taken away: {:?}",
            plan.own
        );
        // And nothing gives it back to the programs.
        assert!(
            plan.for_programs.iter().all(|(given, _)| given != name),
            "{name}: {:?}",
            plan.for_programs
        );
    }
    assert!(plan.own.iter().all(|(name, _)| name != "HOME"));
}

/// Fails if `plan` stops setting `VK_LOADER_LAYERS_DISABLE` for the window,
/// stops taking the layer requests of the environment away from it, or
/// stops giving the programs in the panes the user's own values back.
#[test]
fn the_window_loads_no_layer_of_the_environment_and_the_panes_keep_the_users_own() {
    // Nothing set: implicit layers off for the window, and the programs get
    // the variable taken away again.
    let bare = plan(looked_up(&[]));
    assert_eq!(
        bare.own,
        [(
            VULKAN_LAYERS_DISABLE.to_owned(),
            Some(NO_IMPLICIT_LAYERS.to_owned())
        )]
    );
    assert_eq!(
        bare.for_programs,
        [(VULKAN_LAYERS_DISABLE.to_owned(), None::<String>)]
    );

    // What the user set: taken from the window, given back to the panes.
    let set = plan(looked_up(&[
        ("VK_INSTANCE_LAYERS", "VK_LAYER_x"),
        ("VK_ADD_LAYER_PATH", "/home/u/layers"),
        ("VK_LOADER_LAYERS_DISABLE", "*mesa*"),
    ]));
    assert!(set.own.contains(&(
        VULKAN_LAYERS_DISABLE.to_owned(),
        Some(NO_IMPLICIT_LAYERS.to_owned())
    )));
    assert!(set
        .for_programs
        .contains(&(VULKAN_LAYERS_DISABLE.to_owned(), Some("*mesa*".to_owned()))));
    for (name, value) in [
        ("VK_INSTANCE_LAYERS", "VK_LAYER_x"),
        ("VK_ADD_LAYER_PATH", "/home/u/layers"),
    ] {
        assert!(VULKAN_LAYER_REQUESTS.contains(&name));
        assert!(
            set.own.contains(&(name.to_owned(), None::<String>)),
            "{name}"
        );
        assert!(
            set.for_programs
                .contains(&(name.to_owned(), Some(value.to_owned()))),
            "{name}"
        );
    }

    // Every layer off is stricter than Mimir's own choice: it stays.
    let all_off = plan(looked_up(&[("VK_LOADER_LAYERS_DISABLE", "~all~")]));
    assert_eq!(NO_LAYERS, "~all~");
    assert!(all_off.own.is_empty(), "{:?}", all_off.own);
    assert!(all_off.for_programs.is_empty());
}

fn value_of<'a>(rows: &'a [Row], name: &str) -> &'a Row {
    rows.iter()
        .find(|row| row.name == name)
        .unwrap_or_else(|| panic!("no row {name}"))
}

/// A program without the hardware key is not called like a release program:
/// the row said nothing of it. Whichever way this test is built, the page
/// says how.
///
/// Fails if `features` leaves the missing feature out.
#[test]
fn a_build_without_the_hardware_key_says_so() {
    let without = mimir_ui::started_with::features().contains(&"--no-default-features");
    assert_eq!(without, !cfg!(feature = "hardware-key"));
}

/// The settings page says what the run was started with: the program and
/// whose it is, the arguments, the features, why the vault stays shut, and
/// every variable of the list, set or not.
///
/// Fails if `rows` leaves one of them out, or shows a loaded library as an
/// ordinary value.
#[test]
fn the_settings_page_lists_what_the_run_was_started_with() {
    rust_i18n::set_locale("en");
    let at_start = started(&[
        ("LD_PRELOAD", "/home/u/.cache/x.so"),
        ("HOME", "/home/u"),
        ("WAYLAND_DISPLAY", ""),
    ]);
    let gathered = StartedWith::gather(
        &at_start,
        Some((
            PathBuf::from("/home/u/.local/bin/mimir"),
            Some((1000, 1000)),
        )),
        vec!["--instance".to_owned(), "dev".to_owned()],
    );
    assert_eq!(gathered.owner, Some(Owner::Oneself(1000)));
    assert_eq!(gathered.environment.len(), SHOWN.len());
    let rows = rows(&gathered);
    let text = |key: &str| mimir_ui::text(key, "en");

    let program = value_of(&rows, &text("settings.started_program"));
    assert_eq!(program.value, "/home/u/.local/bin/mimir");
    let owner = value_of(&rows, &text("settings.started_owner"));
    assert!(owner.value.contains("1000"), "{}", owner.value);
    let arguments = value_of(&rows, &text("settings.started_arguments"));
    assert_eq!(arguments.value, "--instance dev");
    let vault = value_of(&rows, &text("settings.started_vault"));
    assert_eq!(vault.standing, Standing::Warning);
    assert!(vault.value.contains("LD_PRELOAD"), "{}", vault.value);
    let note = value_of(&rows, &text("settings.started_note_title"));
    assert!(note.value.contains("LD_PRELOAD"));

    // Every variable of the list has its row.
    for name in SHOWN {
        value_of(&rows, name);
    }
    let preload = value_of(&rows, "LD_PRELOAD");
    assert_eq!(preload.value, "/home/u/.cache/x.so");
    assert_eq!(preload.standing, Standing::Warning);
    let home = value_of(&rows, "HOME");
    assert_eq!(
        (home.value.as_str(), home.standing),
        ("/home/u", Standing::Plain)
    );
    let display = value_of(&rows, "DISPLAY");
    assert_eq!(display.value, text("settings.started_not_set"));
    assert_eq!(display.standing, Standing::Absent);
    let wayland = value_of(&rows, "WAYLAND_DISPLAY");
    assert_eq!(wayland.value, text("settings.started_empty"));
}

/// Who owns the program decides what a root-owned install is worth.
#[test]
fn the_owner_of_the_program_is_the_user_root_or_somebody_else() {
    assert_eq!(Owner::of(1000, 1000), Owner::Oneself(1000));
    assert_eq!(Owner::of(0, 1000), Owner::Root);
    assert_eq!(Owner::of(0, 0), Owner::Root);
    assert_eq!(Owner::of(1001, 1000), Owner::Other(1001));
}

/// A run that could not read its start says so and lists no variable as
/// "not set": nothing is known of them.
#[test]
fn an_unread_environment_is_said_and_no_variable_is_called_unset() {
    rust_i18n::set_locale("en");
    let gathered = StartedWith::gather(&StartEnvironment::default(), None, Vec::new());
    let rows = rows(&gathered);
    let text = |key: &str| mimir_ui::text(key, "en");
    let environment = value_of(&rows, &text("settings.started_environment"));
    assert_eq!(environment.standing, Standing::Warning);
    assert!(rows.iter().all(|row| !SHOWN.contains(&row.name.as_str())));
    assert_eq!(
        value_of(&rows, &text("settings.started_vault")).standing,
        Standing::Warning
    );
}

/// A value is data: it stays on its line and has an end.
///
/// Fails if `shown_value` lets a control character through or stops
/// cutting.
#[test]
fn a_value_is_shown_on_one_line_and_cut_where_it_is_too_long() {
    rust_i18n::set_locale("en");
    assert_eq!(shown_value("a\nb\u{1b}[31mc\u{7}"), "ab[31mc");
    let long = "x".repeat(MAX_SHOWN_CHARS + 50);
    let shown = shown_value(&long);
    assert!(shown.starts_with(&"x".repeat(MAX_SHOWN_CHARS)));
    assert!(!shown.contains(&"x".repeat(MAX_SHOWN_CHARS + 1)));
    assert!(shown.len() > MAX_SHOWN_CHARS, "the cut is said: {shown}");
    assert_eq!(
        shown_value(&"y".repeat(MAX_SHOWN_CHARS)),
        "y".repeat(MAX_SHOWN_CHARS)
    );
}

/// Finding NT-L3 of the review of 25 December 2026: the variables of the
/// dynamic linker were taken away from every pane without a word at the
/// start. The notice that names them says so, in both languages.
///
/// Fails if the sentence leaves `notice.vault_shut_code_loaded`.
#[test]
fn the_notice_of_a_start_with_loaded_code_says_that_the_panes_do_not_inherit_it() {
    for (locale, word) in [("de", "erben"), ("en", "inherit")] {
        let text = mimir_ui::text("notice.vault_shut_code_loaded", locale);
        assert!(text.contains("%{variables}"), "{locale}");
        assert!(text.contains(word), "{locale}: {text}");
        assert!(
            text.contains("environment.d"),
            "{locale}: where it comes from"
        );
    }
    rust_i18n::set_locale("en");
    let said = VaultShut::CodeLoaded(vec!["LD_LIBRARY_PATH"]).notice();
    assert!(
        said.contains("LD_LIBRARY_PATH") && !said.contains("%{"),
        "{said}"
    );
}
