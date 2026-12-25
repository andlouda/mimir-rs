//! Whether the typefaces Mimir is drawn in are installed (`docs/SPEC.md`,
//! "Schriften"; finding P8 of the audit of 25 December 2026).

use mimir_ui::fonts::{missing, notice, NEEDED};
use mimir_ui::theme::{MONO_FONT, PROSE_FONT};

fn installed(families: &[&str]) -> Vec<String> {
    families.iter().map(|family| (*family).to_owned()).collect()
}

/// Fails if `missing` in `src/fonts.rs` stops comparing with what is
/// installed: a machine without the families would again say nothing.
#[test]
fn a_family_that_is_not_installed_is_named() {
    assert_eq!(NEEDED, [MONO_FONT, PROSE_FONT]);
    let both = installed(&[
        "Noto Sans",
        "DejaVu Sans",
        "DejaVu Sans Mono",
        "DejaVu Serif",
    ]);
    assert!(missing(&both).is_empty());
    assert_eq!(notice(&both), None);
    // As a font system may spell them.
    assert!(missing(&installed(&["dejavu sans mono", "DEJAVU SANS"])).is_empty());

    // A family whose name only begins like the needed one is not it.
    let no_mono = installed(&["DejaVu Sans", "DejaVu Sans Mono for Powerline"]);
    assert_eq!(missing(&no_mono), [MONO_FONT]);
    let none = installed(&["Cantarell", "Adwaita Mono"]);
    assert_eq!(missing(&none), [MONO_FONT, PROSE_FONT]);
}

/// The notice names what is missing and what to install, in both
/// languages.
#[test]
fn the_notice_names_the_family_and_the_package() {
    for locale in ["de", "en"] {
        let text = mimir_ui::text("notice.fonts_missing", locale);
        assert!(text.contains("%{fonts}"), "{locale}: {text}");
        for package in ["fonts-dejavu-core", "ttf-dejavu", "dejavu-sans-mono-fonts"] {
            assert!(text.contains(package), "{locale}: {package}");
        }
    }
    rust_i18n::set_locale("en");
    let said = notice(&installed(&["Cantarell"])).expect("a notice");
    assert!(
        said.contains(MONO_FONT) && said.contains(PROSE_FONT),
        "{said}"
    );
}

/// A text system that lists no family at all (the one of the tests of the
/// interface) is no machine without fonts: nothing is said.
#[test]
fn a_list_without_any_family_says_nothing() {
    assert_eq!(notice(&[]), None);
}
