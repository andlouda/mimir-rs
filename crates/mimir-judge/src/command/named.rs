//! One question for every protected name: is this part of a path the name,
//! or can it stand for it (findings J1 and J5 of the review of 24 December
//! 2026)?
//!
//! Each rule had its own way to compare a part of a path with a name it
//! guards: some took a glob for what it can stand for (`/etc/ss?`,
//! `.claud*`), others compared the letters only (`share`, `.config`,
//! `mimir-hook`), and what was written with a wildcard in the second kind
//! went through: `~/.local/shar?/mimir-rs`. Now every such comparison asks
//! here, so a form one rule learns holds for all of them. The scripts of
//! the checking hook on a host ask the same question (`im`).

use super::Glob;

/// How many characters of `name` a part of a path names itself, where it
/// is the name or a glob that can stand for it (`shar?` names four of
/// `share`, `*` none, the name itself all of them). `None` if it cannot
/// stand for it. A shell takes a hidden name only for a glob that begins
/// with the dot itself, so `*` is not `.config`.
pub(super) fn named_of(component: &str, name: &str) -> Option<usize> {
    if component == name {
        return Some(name.chars().count());
    }
    if name.starts_with('.') && !component.starts_with('.') {
        return None;
    }
    Glob::of(component)?.names_of(name)
}

/// Whether a part of a path is this name, or a glob that can stand for it.
pub(super) fn stands_for(component: &str, name: &str) -> bool {
    named_of(component, name).is_some()
}

/// Whether a part of a path is one of these names, or can stand for one.
pub(super) fn stands_for_any(component: &str, names: &[&str]) -> bool {
    names.iter().any(|name| stands_for(component, name))
}

/// Whether a part of a path is a number, or a glob that can stand for one
/// (`1000`, `*`, `1???`, `[0-9]*`): the name of the directory of a user
/// below `/run/user`.
pub(super) fn stands_for_a_number(component: &str) -> bool {
    !component.is_empty()
        && component
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'*' | b'?' | b'[' | b']' | b'-'))
}
