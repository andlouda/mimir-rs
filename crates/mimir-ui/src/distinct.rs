//! Two panes never look alike.
//!
//! Where the header (or the sidebar line) of two or more panes would say
//! the same, each of them says what tells it apart, in this order: more of
//! the directory it works in (as many trailing parts as it takes), then
//! its host, then its tmux session, and as the last resort its number
//! ("#2"). A name the user gave is never changed: the other panes give way
//! to it.
//!
//! The directory comes from the core as the end of a path: "~" for the
//! home directory and "~/src/mimir" below it, "/srv/work" for a short
//! path, "…/nvme/mimir/mimir-rs" for the end of a long one. A label shows
//! its last part ([`last_part`]); this module shows more where needed.
//!
//! Nothing here knows a window; it is tested on its own.

/// The sign before a path whose beginning was left out.
const CUT: &str = "…";

/// What is known of a pane for telling it apart.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Facts {
    /// What the pane would be called if nothing else were called so.
    pub label: String,
    /// The label is a name the user gave: it is never changed.
    pub fixed: bool,
    /// Where its program works, as the core says it (see the module).
    pub directory: Option<String>,
    /// The host it is on.
    pub host: Option<String>,
    /// The tmux session that holds it.
    pub session: Option<String>,
    /// Its number.
    pub pane: u64,
}

/// The parts of a path as the core says it, from the top: "~" stands for
/// the home directory, "/" alone for the root. The sign of a cut is no
/// part.
fn parts(directory: &str) -> Vec<&str> {
    if directory == "/" {
        return vec!["/"];
    }
    directory
        .split('/')
        .filter(|part| !part.is_empty() && *part != CUT)
        .collect()
}

/// The last `count` parts of a path, joined as a path; the whole path
/// where it has no more.
pub fn tail(directory: &str, count: usize) -> String {
    let parts = parts(directory);
    let skip = parts.len().saturating_sub(count.max(1));
    parts[skip..].join("/")
}

/// The last part of a path: what a label shows of it. "~" for the home
/// directory itself.
pub fn last_part(directory: &str) -> String {
    tail(directory, 1)
}

/// The label with `count` trailing parts of its directory in the place of
/// the last one, or behind it where the label does not end with it.
fn with_directory(facts: &Facts, label: &str, count: usize) -> String {
    let Some(directory) = facts.directory.as_deref() else {
        return label.to_owned();
    };
    let last = last_part(directory);
    let longer = tail(directory, count);
    match label.strip_suffix(last.as_str()) {
        Some(before) if !last.is_empty() => format!("{before}{longer}"),
        _ => format!("{label} · {longer}"),
    }
}

/// How many different texts there are.
fn different(labels: &[String]) -> usize {
    let mut sorted: Vec<&String> = labels.iter().collect();
    sorted.sort();
    sorted.dedup();
    sorted.len()
}

/// The labels as they are shown, in the order of `all`.
pub fn distinct_labels(all: &[Facts]) -> Vec<String> {
    let mut shown: Vec<String> = all.iter().map(|facts| facts.label.clone()).collect();
    // Each step only for the panes that still look like another one.
    for step in 0..4 {
        let groups = alike(&shown);
        for group in groups {
            let changeable: Vec<usize> = group
                .iter()
                .copied()
                .filter(|&index| !all[index].fixed)
                .collect();
            // Names of the user take nothing but the number.
            if changeable.is_empty() && step < 3 {
                continue;
            }
            let labels = |make: &dyn Fn(usize) -> String| -> Vec<String> {
                group
                    .iter()
                    .map(|&index| {
                        if all[index].fixed {
                            shown[index].clone()
                        } else {
                            make(index)
                        }
                    })
                    .collect()
            };
            let before = different(&labels(&|index| shown[index].clone()));
            let chosen: Option<Vec<String>> = match step {
                // More of the directory: the fewest parts that tell the
                // most apart.
                0 => {
                    let most = changeable
                        .iter()
                        .filter_map(|&index| all[index].directory.as_deref())
                        .map(|directory| parts(directory).len())
                        .max()
                        .unwrap_or(0);
                    let mut best: Option<(usize, Vec<String>)> = None;
                    for count in 2..=most {
                        let tried =
                            labels(&|index| with_directory(&all[index], &shown[index], count));
                        let told = different(&tried);
                        if told > before && best.as_ref().is_none_or(|(most, _)| told > *most) {
                            best = Some((told, tried));
                        }
                    }
                    best.map(|(_, tried)| tried)
                }
                // The host, then the session: only where they differ.
                1 | 2 => {
                    let fact = |index: usize| {
                        if step == 1 {
                            all[index].host.as_deref()
                        } else {
                            all[index].session.as_deref()
                        }
                    };
                    // A fact that is the same for the whole group tells
                    // nothing, even where it makes a label longer than one
                    // that cannot change (a name of the user).
                    let mut facts: Vec<Option<&str>> =
                        group.iter().map(|&index| fact(index)).collect();
                    facts.sort_unstable();
                    facts.dedup();
                    if facts.len() < 2 {
                        None
                    } else {
                        let tried = labels(&|index| match fact(index) {
                            Some(fact) if !fact.is_empty() => {
                                format!("{} · {fact}", shown[index])
                            }
                            _ => shown[index].clone(),
                        });
                        (different(&tried) > before).then_some(tried)
                    }
                }
                // The number, which is always different. It goes behind a
                // name of the user too: the name stays as it was written,
                // and two panes still never look alike.
                _ => Some(
                    group
                        .iter()
                        .map(|&index| format!("{} #{}", shown[index], all[index].pane))
                        .collect(),
                ),
            };
            if let Some(chosen) = chosen {
                for (&index, label) in group.iter().zip(chosen) {
                    shown[index] = label;
                }
            }
        }
    }
    shown
}

/// The labels as a list in groups shows them, in the order of `all`:
/// `group[i]` names the group `all[i]` stands in (in the sidebar a folder,
/// or a Git directory under its host). Rows in different groups are told
/// apart by the heading of their group already; within a group no two rows
/// ever look alike, by the same steps as [`distinct_labels`].
pub fn distinct_labels_in_groups(all: &[Facts], group: &[usize]) -> Vec<String> {
    debug_assert_eq!(all.len(), group.len(), "a group for every row");
    let mut shown: Vec<String> = all.iter().map(|facts| facts.label.clone()).collect();
    // A row without a group is a group of its own.
    let group_of = |row: usize| group.get(row).copied().unwrap_or(usize::MAX - row);
    let mut names: Vec<usize> = (0..all.len()).map(group_of).collect();
    names.sort_unstable();
    names.dedup();
    for name in names {
        let members: Vec<usize> = (0..all.len())
            .filter(|&row| group_of(row) == name)
            .collect();
        let facts: Vec<Facts> = members.iter().map(|&row| all[row].clone()).collect();
        for (row, label) in members.into_iter().zip(distinct_labels(&facts)) {
            shown[row] = label;
        }
    }
    shown
}

/// The groups of places whose labels are the same, each of two or more.
fn alike(labels: &[String]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (index, label) in labels.iter().enumerate() {
        match groups.iter_mut().find(|group| labels[group[0]] == *label) {
            Some(group) => group.push(index),
            None => groups.push(vec![index]),
        }
    }
    groups.retain(|group| group.len() > 1);
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(pane: u64, directory: &str) -> Facts {
        Facts {
            label: format!("bash · {}", last_part(directory)),
            fixed: false,
            directory: Some(directory.to_owned()),
            host: Some("pi5".to_owned()),
            session: Some(format!("pane-{pane}")),
            pane,
        }
    }

    #[test]
    fn the_home_directory_is_a_tilde_and_a_directory_below_it_its_last_part() {
        assert_eq!(last_part("~"), "~");
        assert_eq!(last_part("~/src/mimir"), "mimir");
        assert_eq!(last_part("/srv/work"), "work");
        assert_eq!(last_part("…/nvme/mimir/mimir-rs"), "mimir-rs");
        assert_eq!(last_part("/"), "/");
        assert_eq!(tail("~/src/mimir", 2), "src/mimir");
        assert_eq!(tail("~/src/mimir", 9), "~/src/mimir");
        assert_eq!(tail("…/nvme/mimir/mimir-rs", 3), "nvme/mimir/mimir-rs");
    }

    #[test]
    fn labels_that_differ_stay_as_they_are() {
        let all = [shell(1, "~/a"), shell(2, "~/b")];
        assert_eq!(distinct_labels(&all), ["bash · a", "bash · b"]);
    }

    #[test]
    fn two_equal_panes_show_more_of_their_directories() {
        let all = [shell(1, "~/one/app"), shell(2, "~/two/app")];
        assert_eq!(distinct_labels(&all), ["bash · one/app", "bash · two/app"]);
    }

    #[test]
    fn two_panes_in_the_same_directory_are_told_apart_by_host_then_session() {
        let mut other = shell(2, "~");
        other.host = Some("build".to_owned());
        let all = [shell(1, "~"), other];
        assert_eq!(
            distinct_labels(&all),
            ["bash · ~ · pi5", "bash · ~ · build"]
        );

        // On the same host: by the session.
        let all = [shell(1, "~"), shell(2, "~")];
        assert_eq!(
            distinct_labels(&all),
            ["bash · ~ · pane-1", "bash · ~ · pane-2"]
        );

        // Without a session: by the number.
        let mut first = shell(1, "~");
        let mut second = shell(2, "~");
        first.session = None;
        second.session = None;
        assert_eq!(
            distinct_labels(&[first, second]),
            ["bash · ~ #1", "bash · ~ #2"]
        );
    }

    #[test]
    fn three_equal_panes_take_as_many_steps_as_each_needs() {
        // Two in the same directory, one elsewhere with the same last part.
        let all = [shell(1, "~/a/x"), shell(2, "~/a/x"), shell(3, "~/b/x")];
        assert_eq!(
            distinct_labels(&all),
            ["bash · a/x · pane-1", "bash · a/x · pane-2", "bash · b/x"]
        );
    }

    #[test]
    fn rows_in_different_groups_are_not_told_apart_from_each_other() {
        // "main" in two Git directories: each under its own heading.
        let main = |pane: u64, directory: &str| Facts {
            label: "main".to_owned(),
            ..shell(pane, directory)
        };
        let all = [
            main(1, "~/src/shop-frontend"),
            main(2, "~/src/shop-backend"),
        ];
        assert_eq!(distinct_labels_in_groups(&all, &[0, 1]), ["main", "main"]);
        // In one list without groups they are told apart, as before.
        assert_eq!(
            distinct_labels(&all),
            ["main · src/shop-frontend", "main · src/shop-backend"]
        );
    }

    #[test]
    fn rows_in_the_same_group_never_look_alike() {
        let main = |pane: u64| Facts {
            label: "main".to_owned(),
            ..shell(pane, "~/src/shop-frontend")
        };
        let other = Facts {
            label: "main".to_owned(),
            ..shell(3, "~/src/shop-backend")
        };
        let all = [main(1), main(2), other];
        assert_eq!(
            distinct_labels_in_groups(&all, &[7, 7, 9]),
            ["main · pane-1", "main · pane-2", "main"]
        );
    }

    #[test]
    fn a_name_the_user_gave_is_never_changed() {
        let named = Facts {
            label: "bash · x".to_owned(),
            fixed: true,
            ..shell(1, "~/a/x")
        };
        let all = [named, shell(2, "~/b/x")];
        assert_eq!(distinct_labels(&all), ["bash · x", "bash · b/x"]);

        // Two equal names stay as they were written, with the number
        // behind them, so that the panes do not look alike.
        let first = Facts {
            label: "build".to_owned(),
            fixed: true,
            ..shell(1, "~")
        };
        let second = Facts {
            label: "build".to_owned(),
            fixed: true,
            ..shell(2, "~")
        };
        assert_eq!(distinct_labels(&[first, second]), ["build #1", "build #2"]);

        // A fact that is the same for both is no difference: a pane beside a
        // named one with the same label gets its number, not its host.
        let named = Facts {
            label: "bash · ~".to_owned(),
            fixed: true,
            session: None,
            ..shell(2, "~")
        };
        let other = Facts {
            label: "bash · ~".to_owned(),
            session: None,
            ..shell(1, "~")
        };
        assert_eq!(
            distinct_labels(&[other, named]),
            ["bash · ~ #1", "bash · ~ #2"]
        );
    }
}
