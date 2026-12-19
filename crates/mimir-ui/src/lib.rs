//! GPUI user interface.

pub mod client;
pub mod markdown;
pub mod split;
pub mod terminal;
pub mod workspace;

// The texts of the interface live in `locales/`, one file per language;
// code never holds them.
rust_i18n::i18n!("locales", fallback = "en");

/// A text of the interface in the given language, for tests and tools. The
/// interface itself uses `rust_i18n::t!` with the language set at start.
pub fn text(key: &str, locale: &str) -> String {
    rust_i18n::t!(key, locale = locale).into_owned()
}
