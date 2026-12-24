//! Whose rules of `permissions.deny` are Mimir's to take out again (finding
//! M1 of the audit of the hooks on hosts, 25 December 2026).
//!
//! A setup with checking adds [`DENY_RULES`] to the rules that stand
//! there, and does not double one the user wrote already. Taking them out
//! again dropped every rule that is in that list, the user's own with
//! them: a host whose user had barred `~/.ssh` before Mimir came was left
//! with less protection than before, and the file did not come back byte
//! for byte either.
//!
//! The rules can be told apart: the backup beside the file is the file
//! from before Mimir ([`crate::claude_hooks::has_entries_of_mimir`] keeps
//! a file with Mimir's entries from ever taking its place). A rule that
//! stands in the backup was the user's and stays. Where there was no file
//! before Mimir, none was. Where that cannot be said (the backup is gone
//! or is no settings file), every rule stays: one rule too many is the
//! safe side, and the plan says so.

use serde_json::Value;

use super::DENY_RULES;

/// What is known of the rules that stood before Mimir's setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Before<'a> {
    /// There was no file before Mimir made one: no rule was the user's.
    NoFile,
    /// The file as it was before Mimir (the backup beside it).
    File(&'a [u8]),
    /// It cannot be said: the backup is gone, cannot be read, or is not to
    /// be believed (a link, another user's, open to others).
    NotKnown,
    /// Mimir noted, when it added its rules, which of [`DENY_RULES`] stood
    /// there already: bit `n` for the rule at place `n` ([`listed`]). This
    /// is what the user had at that moment, whatever stood in the file at
    /// the first setup (finding HT-M4 of the review of 25 December 2026).
    Listed(u16),
}

/// Which of [`DENY_RULES`] stand in these permissions, as the bits of a
/// number: bit `n` for the rule at place `n`.
pub fn listed(permissions: &Value) -> u16 {
    let deny = permissions.get("deny").and_then(Value::as_array);
    let mut bits = 0;
    for (place, rule) in DENY_RULES.into_iter().enumerate() {
        if deny.is_some_and(|deny| deny.iter().any(|one| one.as_str() == Some(rule))) {
            bits |= 1 << place;
        }
    }
    bits
}

/// The rules a number of [`listed`] names.
fn of_bits(bits: u16) -> Vec<&'static str> {
    DENY_RULES
        .into_iter()
        .enumerate()
        .filter(|(place, _)| bits & (1 << place) != 0)
        .map(|(_, rule)| rule)
        .collect()
}

/// Why rules that equal Mimir's stay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// They stood in the file before Mimir's setup.
    YoursBefore,
    /// The file from before Mimir is not there to say whose they are.
    NotKnown,
}

/// Permissions without Mimir's rules, and what stayed of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Without {
    pub permissions: Value,
    /// The rules of [`DENY_RULES`] that still stand in `permissions`, in
    /// the order of the list; empty where none does.
    pub kept: Vec<&'static str>,
    /// Why they stay; `None` where none does.
    pub why: Option<Why>,
}

/// The rules of [`DENY_RULES`] in the `permissions.deny` of a settings
/// file; `None` for bytes that are no settings file. A file without
/// permissions, or with permissions of another shape, has none.
fn rules_in(file: &[u8]) -> Option<Vec<&'static str>> {
    let Ok(Value::Object(object)) = serde_json::from_slice::<Value>(file) else {
        return None;
    };
    let deny = object
        .get(crate::claude_hooks::PERMISSIONS)
        .and_then(|permissions| permissions.get("deny"))
        .and_then(Value::as_array);
    Some(
        DENY_RULES
            .into_iter()
            .filter(|rule| {
                deny.is_some_and(|deny| deny.iter().any(|one| one.as_str() == Some(rule)))
            })
            .collect(),
    )
}

/// `permissions` without the rules of [`DENY_RULES`] that Mimir added: a
/// rule that stood before Mimir stays, and where that is not known every
/// one does. A `deny` left empty goes, and so does an object left empty
/// (`Null`), as [`super::remove_deny_rules`] does it. Permissions of
/// another shape stay as they are.
pub fn remove_own_deny_rules(permissions: &Value, before: Before<'_>) -> Without {
    let yours = match before {
        Before::NoFile => Some(Vec::new()),
        Before::File(file) => rules_in(file),
        Before::NotKnown => None,
        Before::Listed(bits) => Some(of_bits(bits)),
    };
    let standing = |permissions: &Value| -> Vec<&'static str> {
        let deny = permissions.get("deny").and_then(Value::as_array);
        DENY_RULES
            .into_iter()
            .filter(|rule| {
                deny.is_some_and(|deny| deny.iter().any(|one| one.as_str() == Some(rule)))
            })
            .collect()
    };
    let Some(yours) = yours else {
        let kept = standing(permissions);
        let why = (!kept.is_empty()).then_some(Why::NotKnown);
        return Without {
            permissions: permissions.clone(),
            kept,
            why,
        };
    };
    let mut new = permissions.clone();
    let Some(object) = new.as_object_mut() else {
        return Without {
            permissions: new,
            kept: Vec::new(),
            why: None,
        };
    };
    let emptied = match object.get_mut("deny").and_then(Value::as_array_mut) {
        Some(deny) => {
            let before = deny.len();
            deny.retain(|one| {
                !one.as_str()
                    .is_some_and(|rule| DENY_RULES.contains(&rule) && !yours.contains(&rule))
            });
            deny.len() != before && deny.is_empty()
        }
        None => false,
    };
    if emptied {
        object.remove("deny");
    }
    let permissions = if object.is_empty() { Value::Null } else { new };
    let kept = standing(&permissions);
    let why = (!kept.is_empty()).then_some(Why::YoursBefore);
    Without {
        permissions,
        kept,
        why,
    }
}

#[cfg(test)]
mod tests {
    use super::super::add_deny_rules;
    use super::*;
    use serde_json::json;

    /// Finding M1, the scenario of the audit: the user barred `~/.ssh`
    /// before Mimir. Guards the `!yours.contains(&rule)` of
    /// [`remove_own_deny_rules`]: without it (as `remove_deny_rules` did)
    /// the user's two rules go with Mimir's fourteen, and the first
    /// assertion fails.
    #[test]
    fn a_rule_that_stood_before_mimir_stays() {
        let own = json!({"deny": ["Read(~/.ssh/**)", "Read(./.env)", "Edit(~/.ssh/**)"]});
        let file = serde_json::to_vec(&json!({"permissions": own})).unwrap();
        let added = add_deny_rules(&own).unwrap();
        let without = remove_own_deny_rules(&added, Before::File(&file));
        assert_eq!(without.permissions, own);
        assert_eq!(without.kept, ["Read(~/.ssh/**)", "Edit(~/.ssh/**)"]);
        assert_eq!(without.why, Some(Why::YoursBefore));
    }

    #[test]
    fn without_a_file_before_every_rule_of_mimirs_goes() {
        let added = add_deny_rules(&Value::Null).unwrap();
        let without = remove_own_deny_rules(&added, Before::NoFile);
        assert_eq!(without.permissions, Value::Null);
        assert!(without.kept.is_empty());
        assert_eq!(without.why, None);
        // A file before that had no permissions at all: the same.
        let without = remove_own_deny_rules(&added, Before::File(b"{\"model\":\"x\"}"));
        assert_eq!(without.permissions, Value::Null);
        assert_eq!(without.why, None);
    }

    /// Finding HT-M4 of the review of 25 December 2026: the user added a
    /// rule between a setup without checking and one with it. The backup
    /// is from before both and does not have it; what Mimir noted when it
    /// added its own rules does. Guards `Before::Listed`: answered from
    /// the backup (`Before::File`), the user's rule goes with Mimir's.
    #[test]
    fn a_rule_added_after_the_first_setup_stays_by_what_mimir_noted() {
        let later = json!({"deny": ["Edit(**/*.pem)", "Read(./.env)"]});
        let noted = listed(&later);
        assert_eq!(of_bits(noted), ["Edit(**/*.pem)"]);
        let added = add_deny_rules(&later).unwrap();
        assert_eq!(listed(&added), u16::MAX);
        let backup = b"{\"model\":\"opus\"}";
        assert_eq!(
            remove_own_deny_rules(&added, Before::File(backup)).permissions,
            json!({"deny": ["Read(./.env)"]})
        );
        let without = remove_own_deny_rules(&added, Before::Listed(noted));
        assert_eq!(without.permissions, later);
        assert_eq!(without.kept, ["Edit(**/*.pem)"]);
        assert_eq!(without.why, Some(Why::YoursBefore));
        // Nothing noted as the user's: every rule of Mimir's goes, also
        // from a file that is no longer the one Mimir made.
        let all = add_deny_rules(&Value::Null).unwrap();
        let none = remove_own_deny_rules(&all, Before::Listed(0));
        assert_eq!(none.permissions, Value::Null);
        assert_eq!(listed(&Value::Null), 0);
    }

    /// Where nobody can say whose the rules are, none is taken: a rule too
    /// many is the safe side. Guards the arm `Before::NotKnown`, and a
    /// backup that is no settings file: answered as "no file before", both
    /// would take the user's rules out.
    #[test]
    fn where_the_file_before_is_not_known_every_rule_stays() {
        let added = add_deny_rules(&json!({"deny": ["Read(~/.ssh/**)"]})).unwrap();
        for before in [
            Before::NotKnown,
            Before::File(b"not json"),
            Before::File(b"[]"),
        ] {
            let without = remove_own_deny_rules(&added, before);
            assert_eq!(without.permissions, added);
            assert_eq!(without.kept, DENY_RULES);
            assert_eq!(without.why, Some(Why::NotKnown));
        }
        // Nothing of Mimir's there: nothing is said.
        let none = remove_own_deny_rules(&json!({"allow": ["Bash(ls)"]}), Before::NotKnown);
        assert_eq!(none.why, None);
        assert_eq!(none.permissions, json!({"allow": ["Bash(ls)"]}));
    }
}
