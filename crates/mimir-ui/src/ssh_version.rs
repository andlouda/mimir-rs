//! What the program says at start when the `ssh` of this machine is too old
//! for part of what Mimir asks of it (finding P10 of the portability audit;
//! `docs/SPEC.md`, "Mindestens OpenSSH 8.5").
//!
//! The core reads the version and knows what an old one lacks
//! (`mimir_core::ssh::OpenSshVersion::lacks`); this module has the words.
//! Without them an old `ssh` only shows as something that does not happen:
//! the stored password is not handed over, `ssh` asks in the pane, and no
//! page says why.

use mimir_core::ssh::{Lacks, LocalSsh};
use rust_i18n::t;

/// The key of the text for what an `ssh` lacks, or nothing if it lacks
/// nothing.
pub fn notice_key(lacks: Lacks) -> Option<&'static str> {
    match lacks {
        Lacks::Nothing => None,
        Lacks::HostKeys => Some("notice.ssh_old_host_keys"),
        Lacks::HelperAndHostKeys => Some("notice.ssh_old_helper"),
    }
}

/// The notice for the `ssh` that was found, in the language of the run.
/// Nothing for a new enough one, and nothing for one that did not say what
/// it is: a login says what is wrong with an `ssh` that is missing.
pub fn notice(local: LocalSsh) -> Option<String> {
    let LocalSsh::OpenSsh(version) = local else {
        return None;
    };
    let key = notice_key(version.lacks())?;
    let found = format!("{}.{}", version.major, version.minor);
    Some(t!(key, found = found).into_owned())
}

#[cfg(test)]
mod tests {
    use mimir_core::ssh::OpenSshVersion;

    use super::*;

    fn found(major: u32, minor: u32) -> LocalSsh {
        LocalSsh::OpenSsh(OpenSshVersion { major, minor })
    }

    // Fails when `notice` stays silent about an `ssh` that is too old
    // (revert `notice_key` to `None` for one of the two), or speaks about
    // one that is new enough or unknown.
    #[test]
    fn only_an_ssh_that_is_too_old_is_spoken_about() {
        assert_eq!(notice(found(9, 2)), None);
        assert_eq!(notice(found(8, 5)), None);
        assert_eq!(notice(found(10, 0)), None);
        assert_eq!(notice(LocalSsh::Unknown), None);
        let helper = notice(found(8, 0)).expect("8.0 never asks the helper");
        let host_keys = notice(found(8, 4)).expect("8.4 hands over no host key");
        // Two sentences: the version named in them tells them apart as well,
        // so it is their keys that are compared.
        let key = |major, minor| notice_key(OpenSshVersion { major, minor }.lacks());
        assert_eq!(key(8, 0), Some("notice.ssh_old_helper"));
        assert_eq!(key(8, 4), Some("notice.ssh_old_host_keys"));
        assert!(helper.contains("8.0"), "{helper}");
        assert!(host_keys.contains("8.4"), "{host_keys}");
    }

    // Fails when one of the two texts is missing in a language (a key
    // without a text comes back as the key), or does not name the version
    // that is needed.
    #[test]
    fn both_notices_are_there_in_both_languages_and_name_what_is_needed() {
        for lacks in [Lacks::HostKeys, Lacks::HelperAndHostKeys] {
            let key = notice_key(lacks).expect("something is lacking");
            for locale in ["de", "en"] {
                let text = t!(key, found = "8.0", locale = locale).into_owned();
                assert_ne!(text, key, "{locale}");
                assert!(text.contains("8.5"), "{locale}: {text}");
                assert!(text.contains("8.0"), "{locale}: {text}");
            }
        }
    }
}
