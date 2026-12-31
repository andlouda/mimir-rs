//! GPUI user interface.

pub mod access;
pub mod agent_panel;
pub mod agent_tabs;
pub mod ai_page;
pub mod answer_rest;
pub mod audit_page;
pub mod box_words;
pub mod build_features;
pub mod built_from;
pub mod client;
pub mod closing;
pub mod connect_failure;
pub mod copied_profiles;
pub mod corner;
pub mod data_notice;
pub mod desktop_notice;
pub mod distinct;
pub mod early_events;
pub mod ending;
pub mod fonts;
pub mod gate_changes;
pub mod hook_watch;
pub mod hooks_page;
pub mod import_words;
pub mod inbox;
pub mod install_files;
pub mod isolation_marks;
pub mod keyring_words;
pub mod known_hosts_page;
pub mod layout;
pub mod link_opener;
pub mod markdown;
pub mod only_run;
pub mod open_place;
pub mod overview_page;
pub mod page;
pub mod page_layout;
pub mod page_parts;
pub mod pane_folders;
pub mod pane_names;
pub mod places;
pub mod preset_changes;
pub mod preset_view;
pub mod record_page;
pub mod refusal;
pub mod run_mark;
pub mod runtime_view;
pub mod session_list;
pub mod sessions_page;
pub mod settings_entries;
pub mod settings_page;
pub mod shell_diff;
pub mod shortcuts;
pub mod sidebar;
pub mod split;
pub mod ssh_page;
pub mod ssh_version;
pub mod start_checks;
pub mod started_with;
pub mod startup;
pub mod tags;
pub mod terminal;
// The test mode: only in a program built with it (docs/SPEC.md,
// "Testmodus"). A release program has none of these three.
#[cfg(feature = "test-mode")]
pub mod test_gate;
#[cfg(feature = "test-mode")]
pub mod test_interface;
#[cfg(feature = "test-mode")]
pub mod test_mode;
pub mod text_field;
pub mod theme;
pub mod triggers;
pub mod vault_content;
pub mod vault_page;
pub mod void_texts;
pub mod way;
pub mod window_bar;
pub mod workspace;

/// The name of Mimir for the desktop: of its windows (Wayland app id, X11
/// class) and of the desktop entry, icon and description that
/// `ci/install-local.sh` installs.
pub const APP_ID: &str = mimir_core::instance::APP_ID;

// The texts of the interface live in `locales/`, one file per language;
// code never holds them.
rust_i18n::i18n!("locales", fallback = "en");

/// A text of the interface in the given language, for tests and tools. The
/// interface itself uses `rust_i18n::t!` with the language set at start.
pub fn text(key: &str, locale: &str) -> String {
    rust_i18n::t!(key, locale = locale).into_owned()
}

/// The language of the interface for an environment: German if the system
/// says so, English otherwise. `variable` looks up an environment variable.
pub fn locale_from(variable: impl Fn(&str) -> Option<String>) -> &'static str {
    let language = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|name| variable(name).filter(|value| !value.is_empty()))
        .unwrap_or_default();
    if language.starts_with("de") {
        "de"
    } else {
        "en"
    }
}
