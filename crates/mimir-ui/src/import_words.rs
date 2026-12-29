//! What the window says after taking over the SSH profiles and the known
//! hosts of the old Mimir (`docs/SPEC.md`, "Bekannte Hosts der
//! Go-Version").
//!
//! A sentence is built from the parts that are not zero, each counted in
//! the singular or the plural as its number asks: "1 profile taken over",
//! "3 lines without a usable entry". A count of nothing is left out; where
//! nothing at all was found, one sentence says so. The names of the hosts
//! that were taken over and of those with another key follow the counts.
//!
//! Every function takes the language, so that both are tested in one run.
//! Nothing here knows a window.

use rust_i18n::t;

/// The most names of hosts the window lists after an import of known
/// hosts, each list; the rest is counted.
pub const KNOWN_HOSTS_LISTED: usize = 12;

/// What came of the profiles, as the core counted it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProfileCounts {
    pub added: u32,
    pub known: u32,
    pub skipped: u32,
}

/// What came of the known hosts, as the core counted it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HostCounts<'a> {
    pub taken: &'a [String],
    pub taken_hashed: u32,
    pub known: u32,
    pub conflicts: &'a [String],
    pub conflicts_hashed: u32,
    pub markers: u32,
    pub skipped: u32,
}

/// One counted part in the language: the text of `<key>_one` for one, of
/// `<key>_other` with the number for more; `None` for none.
fn counted(key: &str, count: usize, locale: &str) -> Option<String> {
    let one = format!("{key}_one");
    let other = format!("{key}_other");
    match count {
        0 => None,
        1 => Some(t!(one.as_str(), locale = locale).into_owned()),
        _ => Some(t!(other.as_str(), count = count, locale = locale).into_owned()),
    }
}

/// The parts that are not zero, in the sentence of the text `key`; `None`
/// if every part is zero.
fn sentence(key: &str, parts: Vec<Option<String>>, locale: &str) -> Option<String> {
    let parts: Vec<String> = parts.into_iter().flatten().collect();
    (!parts.is_empty()).then(|| t!(key, parts = parts.join(", "), locale = locale).into_owned())
}

/// What is said about the profiles: `None` where every count is zero.
pub fn profiles_said(counts: ProfileCounts, locale: &str) -> Option<String> {
    sentence(
        "import.profiles",
        vec![
            counted("import.profiles_added", counts.added as usize, locale),
            counted("import.profiles_known", counts.known as usize, locale),
            counted("import.profiles_skipped", counts.skipped as usize, locale),
        ],
        locale,
    )
}

/// A list of names of hosts, cut after [`KNOWN_HOSTS_LISTED`] with the
/// rest counted.
fn list(names: &[String], locale: &str) -> String {
    if names.len() <= KNOWN_HOSTS_LISTED {
        names.join(", ")
    } else {
        t!(
            "known_hosts.more",
            names = names[..KNOWN_HOSTS_LISTED].join(", "),
            count = names.len() - KNOWN_HOSTS_LISTED,
            locale = locale
        )
        .into_owned()
    }
}

/// What is said about the known hosts: the counts that are not zero, then
/// the names of the hosts taken over, how many of those had a hashed name,
/// and the names of the hosts with another key. No key is in it. `None`
/// where every count is zero.
pub fn hosts_said(counts: HostCounts<'_>, locale: &str) -> Option<String> {
    let taken = counts.taken.len() + counts.taken_hashed as usize;
    let conflicts = counts.conflicts.len() + counts.conflicts_hashed as usize;
    let mut said = sentence(
        "import.hosts",
        vec![
            counted("import.hosts_taken", taken, locale),
            counted("import.hosts_known", counts.known as usize, locale),
            counted("import.hosts_conflicts", conflicts, locale),
            counted("import.hosts_markers", counts.markers as usize, locale),
            counted("import.hosts_skipped", counts.skipped as usize, locale),
        ],
        locale,
    )?;
    if !counts.taken.is_empty() {
        said.push(' ');
        said.push_str(&t!(
            "known_hosts.taken_names",
            names = list(counts.taken, locale),
            locale = locale
        ));
    }
    if counts.taken_hashed > 0 {
        said.push(' ');
        said.push_str(&t!(
            "known_hosts.hashed",
            count = counts.taken_hashed,
            locale = locale
        ));
    }
    // A hashed name that clashes has nothing to show: it is counted in
    // the sentence before.
    if !counts.conflicts.is_empty() {
        said.push(' ');
        said.push_str(&t!(
            "known_hosts.conflict_names",
            names = list(counts.conflicts, locale),
            locale = locale
        ));
    }
    Some(said)
}

/// What is said about both: the profiles first, then the known hosts,
/// each only where something came of it; that nothing new was found where
/// nothing came of either.
pub fn import_said(
    profiles: Option<ProfileCounts>,
    hosts: Option<HostCounts<'_>>,
    locale: &str,
) -> String {
    let said: Vec<String> = [
        profiles.and_then(|counts| profiles_said(counts, locale)),
        hosts.and_then(|counts| hosts_said(counts, locale)),
    ]
    .into_iter()
    .flatten()
    .collect();
    if said.is_empty() {
        t!("import.nothing", locale = locale).into_owned()
    } else {
        said.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn a_zero_is_left_out_and_one_is_said_in_the_singular() {
        let counts = ProfileCounts {
            added: 1,
            known: 0,
            skipped: 0,
        };
        assert_eq!(
            profiles_said(counts, "en").as_deref(),
            Some("From the old Mimir: 1 profile taken over.")
        );
        assert_eq!(
            profiles_said(counts, "de").as_deref(),
            Some("Aus dem alten Mimir: 1 Profil übernommen.")
        );
    }

    #[test]
    fn more_than_one_is_said_in_the_plural() {
        let counts = ProfileCounts {
            added: 3,
            known: 2,
            skipped: 1,
        };
        assert_eq!(
            profiles_said(counts, "en").as_deref(),
            Some(
                "From the old Mimir: 3 profiles taken over, 2 profiles here already, \
                 1 profile not usable."
            )
        );
        assert_eq!(
            profiles_said(counts, "de").as_deref(),
            Some(
                "Aus dem alten Mimir: 3 Profile übernommen, 2 Profile schon vorhanden, \
                 1 Profil nicht verwendbar."
            )
        );
    }

    #[test]
    fn no_word_counts_zero_or_hedges_the_number() {
        let taken = names(&["build.example.org"]);
        let hosts = HostCounts {
            taken: &taken,
            skipped: 1,
            ..HostCounts::default()
        };
        for locale in ["en", "de"] {
            let said = import_said(
                Some(ProfileCounts {
                    added: 2,
                    ..ProfileCounts::default()
                }),
                Some(hosts),
                locale,
            );
            assert!(!said.contains(" 0 ") && !said.contains(": 0"), "{said}");
            assert!(!said.contains("(s)") && !said.contains("(e)"), "{said}");
            assert!(
                !said.contains("1 lines") && !said.contains("1 Zeilen"),
                "{said}"
            );
            assert!(said.contains("build.example.org"), "{said}");
        }
        assert_eq!(
            import_said(None, Some(hosts), "en"),
            "Known hosts of the old Mimir: 1 taken over, 1 line without a usable entry. \
             Taken over: build.example.org."
        );
        assert_eq!(
            import_said(None, Some(hosts), "de"),
            "Bekannte Hosts des alten Mimir: 1 übernommen, 1 Zeile ohne brauchbaren Eintrag. \
             Übernommen: build.example.org."
        );
    }

    #[test]
    fn the_known_hosts_are_counted_and_named_in_both_languages() {
        let taken = names(&["[10.0.0.6]:2222", "build.example.org"]);
        let conflicts = names(&["old.example.org"]);
        let hosts = HostCounts {
            taken: &taken,
            taken_hashed: 1,
            known: 4,
            conflicts: &conflicts,
            conflicts_hashed: 1,
            markers: 1,
            skipped: 2,
        };
        assert_eq!(
            hosts_said(hosts, "en").as_deref(),
            Some(
                "Known hosts of the old Mimir: 3 taken over, 4 known already, \
                 2 not taken over (another key is known for those hosts, or Mimir cannot tell), \
                 1 with @cert-authority or @revoked not taken over, \
                 2 lines without a usable entry. \
                 Taken over: [10.0.0.6]:2222, build.example.org. \
                 Also 1 with a hashed name that cannot be shown. \
                 Another key, not taken over (compare the fingerprint over another way): \
                 old.example.org."
            )
        );
        let german = hosts_said(hosts, "de").expect("something is said");
        assert!(
            german.starts_with(
                "Bekannte Hosts des alten Mimir: 3 übernommen, 4 schon bekannt, \
                 2 nicht übernommen (für diese Hosts ist ein anderer Schlüssel bekannt, oder \
                 Mimir kann es nicht sagen), \
                 1 mit @cert-authority oder @revoked nicht übernommen, \
                 2 Zeilen ohne brauchbaren Eintrag."
            ),
            "{german}"
        );
    }

    #[test]
    fn where_nothing_came_of_either_it_says_that_nothing_new_was_found() {
        let nothing = ProfileCounts::default();
        let no_hosts = HostCounts::default();
        assert_eq!(
            import_said(Some(nothing), Some(no_hosts), "en"),
            "The old Mimir had nothing new to take over: no profiles and no known hosts."
        );
        assert_eq!(
            import_said(Some(nothing), Some(no_hosts), "de"),
            "Im alten Mimir gab es nichts Neues zu übernehmen: keine Profile und keine \
             bekannten Hosts."
        );
        // Profiles that were all there already are something to say.
        let known = ProfileCounts {
            known: 2,
            ..ProfileCounts::default()
        };
        assert_eq!(
            import_said(Some(known), Some(no_hosts), "en"),
            "From the old Mimir: 2 profiles here already."
        );
    }

    #[test]
    fn a_long_list_of_hosts_is_cut_and_the_rest_counted() {
        let taken: Vec<String> = (1..=20)
            .map(|n| format!("host{n:02}.example.org"))
            .collect();
        let hosts = HostCounts {
            taken: &taken,
            ..HostCounts::default()
        };
        let said = hosts_said(hosts, "en").expect("something is said");
        assert!(said.contains("host12.example.org"), "{said}");
        assert!(!said.contains("host13.example.org"), "{said}");
        assert!(said.contains("and 8 more"), "{said}");
    }
}
