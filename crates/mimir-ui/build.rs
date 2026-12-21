//! Tells cargo to build the interface anew when a locale file changes.
//!
//! `rust_i18n::i18n!("locales")` in `src/lib.rs` reads the folder of the
//! translations while the crate is compiled, but cargo does not see that
//! read: without this script a change to `locales/de.yml` or
//! `locales/en.yml` alone left the old strings in the built program. A
//! folder named here is watched with every file below it
//! (`crates/mimir-ui/tests/locales.rs` checks that it is the folder the
//! macro reads).

fn main() {
    println!("cargo:rerun-if-changed=locales");
    println!("cargo:rerun-if-changed=build.rs");
}
