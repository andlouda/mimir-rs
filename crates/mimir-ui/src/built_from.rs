//! What the program is built from: every package that is in a build for
//! Linux, with its version and the licence it is used under (finding S1 of
//! the supply-chain audit; `docs/SPEC.md`, "Bestandteile und Lizenzen").
//!
//! The list is the file `THIRD-PARTY.md` at the root of the repository,
//! written by `ci/third-party.sh` and checked by `ci/check.sh` against
//! `Cargo.lock`. It is compiled into the program, so that it cannot be
//! parted from it: whoever has the program has the list.
//!
//! - The settings page shows a summary ([`summary`]): how many packages,
//!   how many under each licence, and the ones about which something is
//!   still to decide.
//! - A button there opens the whole list in the place of the page's
//!   content ([`whole`]). It is plain text in a few blocks, made when it is
//!   opened and not before: the page does not build hundreds of rows on
//!   every frame for a list few people read (RC-5 of the review).
//! - `mimir --third-party` prints the file ([`print`]).
//!
//! Nothing here is read from a file at run time and nothing is asked of the
//! core: the list is the same for every run of one build.

use std::collections::BTreeMap;
use std::io::Write;
use std::sync::OnceLock;

use gpui::{div, prelude::*, rgb, Div, Stateful};
use rust_i18n::t;

use crate::page;
use crate::theme::{m, INDENT, ROW_HEIGHT, TEXT, TEXT_LINE};

/// The list as it stands in the repository.
pub const LIST: &str = include_str!("../../../THIRD-PARTY.md");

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

/// Every package of the list, in its order (by name). Read from the text
/// once.
pub fn parts() -> &'static [Part] {
    static PARTS: OnceLock<Vec<Part>> = OnceLock::new();
    PARTS.get_or_init(|| LIST.lines().filter_map(part_of).collect())
}

/// How many packages are used under each licence: the most used first, and
/// by name where two are used as often.
pub fn counts() -> Vec<(&'static str, usize)> {
    let mut by_licence: BTreeMap<&'static str, usize> = BTreeMap::new();
    for part in parts() {
        *by_licence.entry(part.taken).or_default() += 1;
    }
    let mut counts: Vec<(&'static str, usize)> = by_licence.into_iter().collect();
    // Stable: the names stay in their order among equal numbers.
    counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    counts
}

/// The packages about which something is still to decide.
pub fn noted() -> impl Iterator<Item = &'static Part> {
    parts().iter().filter(|part| !part.note.is_empty())
}

/// How many lines one block of the whole list holds. A block is one text;
/// a few of them are laid out faster than one of many hundred lines.
const BLOCK: usize = 50;

/// The whole list as plain text, one line per package, in blocks of
/// [`BLOCK`] lines. Made the first time it is asked for.
pub fn blocks() -> &'static [String] {
    static BLOCKS: OnceLock<Vec<String>> = OnceLock::new();
    BLOCKS.get_or_init(|| {
        parts()
            .chunks(BLOCK)
            .map(|chunk| {
                let lines: Vec<String> = chunk
                    .iter()
                    .map(|part| format!("{} {}  {}", part.name, part.version, part.licence_line()))
                    .collect();
                lines.join("\n")
            })
            .collect()
    })
}

/// Prints the list as it is. A reader that is gone is no failure.
pub fn print() {
    let _ = std::io::stdout().write_all(LIST.as_bytes());
}

/// Above and below the text of a row, so that a row with one line of text
/// is [`ROW_HEIGHT`] high.
const ROW_INSET: f32 = (ROW_HEIGHT - TEXT_LINE) / 2.;

/// The two cells of a row: both take half, so every row starts its second
/// cell at one edge.
fn cell() -> Div {
    div().flex_1().min_w_0()
}

/// A row of two cells: what is read first, and what is said about it.
fn row(first: String, second: String) -> Div {
    div()
        .py(m(ROW_INSET))
        .flex()
        .items_start()
        .gap(m(INDENT))
        .child(cell().child(first))
        .child(cell().text_color(rgb(TEXT)).child(second))
}

/// The row with the button that opens or closes the whole list.
fn button_row(button: Stateful<Div>) -> Div {
    div().py(m(ROW_INSET)).flex().child(button)
}

/// The section of the settings page: how many packages there are, how many
/// under each licence, what is still to decide, and the button that opens
/// the whole list. Read only, and a few rows.
pub(crate) fn summary(button: Stateful<Div>) -> Vec<Div> {
    let mut rows = vec![
        page::section(t!("settings.built_from").into_owned())
            .debug_selector(|| "settings-built-from".into()),
        div()
            .py(m(ROW_INSET))
            .debug_selector(|| "settings-built-from-about".into())
            .child(t!("settings.built_from_about", count = parts().len()).into_owned()),
        div()
            .h(m(ROW_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .gap(m(INDENT))
            .child(cell().child(page::column_head(
                t!("settings.built_from_licence").into_owned(),
            )))
            .child(cell().child(page::column_head(
                t!("settings.built_from_packages").into_owned(),
            ))),
    ];
    for (index, (licence, count)) in counts().into_iter().enumerate() {
        rows.push(
            row(licence.to_owned(), count.to_string())
                .debug_selector(move || format!("settings-built-from-licence-{index}")),
        );
    }
    let mut noted = noted().peekable();
    if noted.peek().is_some() {
        rows.push(
            div()
                .h(m(ROW_HEIGHT))
                .flex_none()
                .flex()
                .items_center()
                .child(page::column_head(
                    t!("settings.built_from_noted").into_owned(),
                )),
        );
    }
    for (index, part) in noted.enumerate() {
        rows.push(
            row(
                format!("{} {}", part.name, part.version),
                part.licence_line(),
            )
            .debug_selector(move || format!("settings-built-from-noted-{index}")),
        );
    }
    rows.push(button_row(button));
    rows
}

/// The whole list, in the place of the content of the page: its name, the
/// button that closes it, and every package on a line of plain text.
pub(crate) fn whole(button: Stateful<Div>) -> Vec<Div> {
    let mut rows = vec![
        page::section(t!("settings.built_from").into_owned())
            .debug_selector(|| "settings-built-from-whole".into()),
        button_row(button),
    ];
    for block in blocks() {
        // A line that does not fit takes another one; nothing is cut.
        rows.push(div().min_w_0().child(block.clone()));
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

    // Fails when `THIRD-PARTY.md` names a package or a version that
    // `Cargo.lock` does not hold (the list was not written anew after a
    // change of the lock), when `part_of` reads a line of the table
    // wrongly, and when `ci/third-party.sh` leaves out what every build
    // holds or takes in what is for another system. That the list is
    // exactly what the script writes is checked by `ci/check.sh`.
    #[test]
    fn the_list_in_the_program_names_packages_of_the_lock_that_a_linux_build_holds() {
        let listed: BTreeSet<String> = parts()
            .iter()
            .map(|part| format!("{} {}", part.name, part.version))
            .collect();
        assert!(listed.len() > 100, "the table was not read: {listed:?}");
        assert_eq!(listed.len(), parts().len(), "a package stands twice");
        // The list holds the packages of a build for Linux, Cargo.lock
        // those for every system: every line is a package of the lock, and
        // the ones the program is made of by name are among them.
        let locked = locked();
        let foreign: Vec<&String> = listed.difference(&locked).collect();
        assert!(foreign.is_empty(), "not in Cargo.lock: {foreign:?}");
        for name in ["gpui", "alacritty_terminal", "tokio", "zbus", "argon2"] {
            assert!(
                parts().iter().any(|part| part.name == name),
                "{name} is in every build and not in the list"
            );
        }
        // What is for other systems only is in no program built here.
        for name in ["windows-sys", "objc2", "js-sys"] {
            assert!(
                parts().iter().all(|part| part.name != name),
                "{name} is for another system"
            );
        }
    }

    // Fails when the summary counts otherwise than the list (a licence
    // dropped, a package counted twice), or when the whole list as text
    // loses a package.
    #[test]
    fn the_summary_and_the_text_hold_every_package_once() {
        let counted: usize = counts().iter().map(|(_, count)| count).sum();
        assert_eq!(counted, parts().len());
        // The most used licence stands first.
        let numbers: Vec<usize> = counts().iter().map(|(_, count)| *count).collect();
        assert!(
            numbers.windows(2).all(|pair| pair[0] >= pair[1]),
            "{numbers:?}"
        );
        let lines: usize = blocks().iter().map(|block| block.lines().count()).sum();
        assert_eq!(lines, parts().len());
        assert!(blocks().iter().all(|block| block.lines().count() <= BLOCK));
        let first = &parts()[0];
        assert!(blocks()[0].starts_with(&format!("{} {}", first.name, first.version)));
        // What is still to decide is in the summary, not only in the list.
        assert!(noted().any(|part| part.name == "option-ext"));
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
                allowed.contains(part.taken),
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
