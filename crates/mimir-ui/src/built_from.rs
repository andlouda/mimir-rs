//! What the program is built from: every package of `Cargo.lock` with its
//! version and the licence it is used under (finding S1 of the supply-chain
//! audit; `docs/SPEC.md`, "Bestandteile und Lizenzen").
//!
//! The list is the file `THIRD-PARTY.md` at the root of the repository,
//! written by `ci/third-party.sh` and checked by `ci/check.sh` against
//! `Cargo.lock`. It is compiled into the program, so that it cannot be
//! parted from it: whoever has the program has the list. The settings page
//! shows it ([`section`]) and `mimir --third-party` prints it ([`print`]).
//!
//! Nothing here is read from a file at run time and nothing is asked of the
//! core: the list is the same for every run of one build.

use std::io::Write;

use gpui::{div, prelude::*, rgb, Div};
use rust_i18n::t;

use crate::page;
use crate::theme::{m, INDENT, ROW_HEIGHT, TEXT, TEXT_LINE};

/// The list as it stands in the repository.
pub const LIST: &str = include_str!("../../../THIRD-PARTY.md");

/// What a line says where no machine has read the package's manifest yet:
/// it is for another system and in no program built here.
pub const NOT_FETCHED: &str = "not fetched";

/// One package of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    pub name: &'static str,
    pub version: &'static str,
    /// The licence as the package's own manifest states it.
    pub stated: &'static str,
    /// The licence the package is used under, where the manifest gives a
    /// choice.
    pub taken: &'static str,
    /// What is still to decide about it, or empty.
    pub note: &'static str,
}

impl Part {
    /// The licence of the row: the one that is taken, what the package
    /// offers where that is more, and the note.
    pub fn licence_line(&self) -> String {
        let mut line = self.taken.to_owned();
        if self.stated != self.taken {
            line.push_str("  (");
            line.push_str(self.stated);
            line.push(')');
        }
        if !self.note.is_empty() {
            line.push_str("  \u{2013} ");
            line.push_str(self.note);
        }
        line
    }
}

/// The package of a line of the list's table, or nothing for every other
/// line (text, the head of the table, the rule under it).
fn part_of(line: &'static str) -> Option<Part> {
    let mut cells = line
        .strip_prefix('|')?
        .strip_suffix('|')?
        .split('|')
        .map(str::trim);
    let part = Part {
        name: cells.next()?,
        version: cells.next()?,
        stated: cells.next()?,
        taken: cells.next()?,
        note: cells.next()?,
    };
    if cells.next().is_some() || part.name == "Crate" || part.name.starts_with("---") {
        return None;
    }
    Some(part)
}

/// Every package of the list, in its order (by name).
pub fn parts() -> Vec<Part> {
    LIST.lines().filter_map(part_of).collect()
}

/// Prints the list as it is. A reader that is gone is no failure.
pub fn print() {
    let _ = std::io::stdout().write_all(LIST.as_bytes());
}

/// Above and below the text of a row, so that a row with one line of text
/// is [`ROW_HEIGHT`] high.
const ROW_INSET: f32 = (ROW_HEIGHT - TEXT_LINE) / 2.;

/// The two cells of a row: both take half, so every row starts its licence
/// at one edge.
fn cell() -> Div {
    div().flex_1().min_w_0()
}

/// The section of the settings page: how many packages there are and where
/// the list is, then every package with its licence. Read only.
pub(crate) fn section() -> Vec<Div> {
    let parts = parts();
    let mut rows = Vec::with_capacity(parts.len() + 3);
    rows.push(
        page::section(t!("settings.built_from").into_owned())
            .debug_selector(|| "settings-built-from".into()),
    );
    rows.push(
        div()
            .py(m(ROW_INSET))
            .debug_selector(|| "settings-built-from-about".into())
            .child(t!("settings.built_from_about", count = parts.len()).into_owned()),
    );
    rows.push(
        div()
            .h(m(ROW_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .gap(m(INDENT))
            .child(cell().child(page::column_head(
                t!("settings.built_from_package").into_owned(),
            )))
            .child(cell().child(page::column_head(
                t!("settings.built_from_licence").into_owned(),
            ))),
    );
    for (index, part) in parts.iter().enumerate() {
        rows.push(
            div()
                .debug_selector(move || format!("settings-built-from-{index}"))
                .py(m(ROW_INSET))
                .flex()
                .items_start()
                .gap(m(INDENT))
                .child(cell().child(format!("{} {}", part.name, part.version)))
                .child(cell().text_color(rgb(TEXT)).child(part.licence_line())),
        );
    }
    rows
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// The packages `Cargo.lock` takes from the registry, as `name version`.
    fn locked() -> BTreeSet<String> {
        let lock = include_str!("../../../Cargo.lock");
        let mut found = BTreeSet::new();
        for package in lock.split("[[package]]").skip(1) {
            let value = |key: &str| {
                package
                    .lines()
                    .find_map(|line| line.strip_prefix(key))
                    .map(|value| value.trim_matches('"').to_owned())
            };
            // A crate of this workspace has no source.
            if value("source = ").is_none() {
                continue;
            }
            let name = value("name = ").expect("a package has a name");
            let version = value("version = ").expect("a package has a version");
            found.insert(format!("{name} {version}"));
        }
        found
    }

    // Fails when `THIRD-PARTY.md` is not written anew after a change of
    // `Cargo.lock` (and when `part_of` reads a line of the table wrongly):
    // the list in the program would then name other packages than the
    // program holds.
    #[test]
    fn the_list_in_the_program_names_exactly_the_packages_of_the_lock() {
        let listed: BTreeSet<String> = parts()
            .iter()
            .map(|part| format!("{} {}", part.name, part.version))
            .collect();
        assert!(listed.len() > 100, "the table was not read: {listed:?}");
        assert_eq!(listed, locked());
        assert_eq!(listed.len(), parts().len(), "a package stands twice");
    }

    // Fails when a line is taken into `ci/licences-allowed.txt` without the
    // list being written anew, or the other way round: every licence the
    // program says it takes is one that is allowed.
    #[test]
    fn every_licence_that_is_taken_is_an_allowed_one() {
        let allowed: BTreeSet<&str> = include_str!("../../../ci/licences-allowed.txt")
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .collect();
        for part in parts() {
            assert!(
                part.taken == NOT_FETCHED || allowed.contains(part.taken),
                "{} {} is taken under {:?}",
                part.name,
                part.version,
                part.taken
            );
        }
    }

    // Fails when `part_of` takes text, the head of the table or the rule
    // under it for a package, or drops the note.
    #[test]
    fn only_the_rows_of_the_table_are_packages() {
        assert_eq!(part_of("# What Mimir is built from"), None);
        assert_eq!(
            part_of("| Crate | Version | Licence | Taken | Note |"),
            None
        );
        assert_eq!(part_of("| --- | --- | --- | --- | --- |"), None);
        assert_eq!(part_of("| too | few | cells |"), None);
        assert_eq!(part_of("| a | 1 | MIT | MIT |  | one too many |"), None);
        let part = part_of("| some-crate | 1.2.3 | MIT OR Apache-2.0 | MIT |  |").unwrap();
        assert_eq!(
            (part.name, part.version, part.stated, part.taken, part.note),
            ("some-crate", "1.2.3", "MIT OR Apache-2.0", "MIT", "")
        );
        assert_eq!(part.licence_line(), "MIT  (MIT OR Apache-2.0)");
        let noted = part_of("| x | 1 | MPL-2.0 | MPL-2.0 | owner to confirm |").unwrap();
        assert_eq!(noted.licence_line(), "MPL-2.0  \u{2013} owner to confirm");
    }
}
