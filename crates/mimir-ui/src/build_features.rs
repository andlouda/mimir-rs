//! What this build of the program holds and what it was built without.
//!
//! Some parts are behind a feature of cargo, so that a build for somebody
//! who does not need them carries none of their code (finding S5 of the
//! supply-chain audit; `docs/SPEC.md`, "Bestandteile und Lizenzen"). A page
//! that would offer such a part says that this build is without it,
//! instead of looking as if the part were broken.

/// Whether this program can talk to a hardware key at a USB port (feature
/// `hardware-key`, on by default). Without it the library for FIDO2 keys
/// and everything it brings along (a second crypto library, a certificate
/// parser, the C code of HIDAPI and with it `libudev` as something the
/// program needs to start) is not in the program.
pub const HARDWARE_KEY: bool = cfg!(feature = "hardware-key");

/// The key of the sentence the vault page says where a run cannot talk to
/// hardware keys: because this build is without them, or because this run
/// was started without one (a run a test drives).
pub fn keys_unavailable_key(built_with_keys: bool) -> &'static str {
    if built_with_keys {
        "vault.keys_unavailable"
    } else {
        "vault.keys_not_built"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Fails when `keys_unavailable_key` gives the sentence of a run for a
    // build without hardware keys (revert its `else` arm to
    // "vault.keys_unavailable"): the page would then tell the user of such
    // a build that only this run is without keys.
    #[test]
    fn a_build_without_hardware_keys_says_so_in_words_of_its_own() {
        assert_eq!(keys_unavailable_key(true), "vault.keys_unavailable");
        assert_eq!(keys_unavailable_key(false), "vault.keys_not_built");
        for locale in ["de", "en"] {
            let run = crate::text(keys_unavailable_key(true), locale);
            let build = crate::text(keys_unavailable_key(false), locale);
            assert_ne!(run, build, "{locale}");
            // A key without a text comes back as the key itself.
            assert_ne!(build, "vault.keys_not_built", "{locale}");
            assert!(build.contains("hardware-key"), "{locale}: {build}");
        }
    }

    // What the vault page says is what the core can do. Fails when the
    // feature of this crate no longer switches on the one of the core
    // (`hardware-key = ["mimir-core/hardware-key"]` in `Cargo.toml`), or when
    // the constant is written as a plain value: the page would then offer
    // keys to a core that knows none, or the other way round. (Until 25
    // December 2026 this compared the constant with its own definition.)
    #[test]
    fn the_program_says_what_its_core_was_built_with() {
        assert_eq!(HARDWARE_KEY, mimir_core::HARDWARE_KEY);
    }
}
