//! The jump hosts of a profile as the page "AI" shows them before the user
//! confirms it (`docs/SPEC.md`, "Ketten von Jump Hosts", "Siegel"). The way
//! of a profile is one sealed field, `jump`: nothing for none, the hop
//! itself for one, a list for more. Everything here came from a file: data.

use serde_json::{Map, Value};

/// The name of the field.
const FIELD: &str = "jump";

/// The hops of the sealed part of a profile, in the order of the way.
pub(super) fn hops_in(content: &Value) -> Vec<&Value> {
    match content.get(FIELD) {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(hops)) => hops.iter().collect(),
        // A field of no form a profile has is shown all the same: what is
        // confirmed is what was seen.
        Some(hop) => vec![hop],
    }
}

/// How the login at each hop goes: it is sealed with the hop, and the way
/// itself says only where it leads. Named `jump.auth` where there is one
/// hop, `jump.2.auth` where there are more.
pub(super) fn logins_in(content: &Value) -> Vec<(String, String)> {
    let hops = hops_in(content);
    let mut found = Vec::new();
    for (index, hop) in hops.iter().enumerate() {
        for name in ["auth", "key_path", "slot"] {
            let value = super::field_text(hop.get(name)).filter(|value| !value.is_empty());
            let Some(value) = value else {
                continue;
            };
            let name = if hops.len() == 1 {
                format!("{FIELD}.{name}")
            } else {
                format!("{FIELD}.{}.{name}", index + 1)
            };
            found.push((name, value));
        }
    }
    found
}

/// The two contents with their hops by number, where one of them has several:
/// so that a comparison names the hop and the field of it that differs
/// (`jump.2.host`), and a hop that was put in, taken out or moved shows as
/// every field that is another now. With at most one hop on both sides they
/// are as they were.
pub(super) fn numbered(sealed: &Value, now: &Value) -> (Value, Value) {
    let several = [sealed, now]
        .iter()
        .any(|content| matches!(content.get(FIELD), Some(Value::Array(_))));
    let by_number = |content: &Value| {
        let mut content = content.clone();
        if several && content.is_object() {
            let hops: Map<String, Value> = hops_in(&content)
                .into_iter()
                .enumerate()
                .map(|(index, hop)| ((index + 1).to_string(), hop.clone()))
                .collect();
            content[FIELD] = Value::Object(hops);
        }
        content
    };
    (by_number(sealed), by_number(now))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn hop(host: &str) -> Value {
        json!({"host": host, "port": 22, "user": "", "auth": "agent", "key_path": ""})
    }

    /// Fails if a changed hop of a chain were compared as one text or not at
    /// all (`numbered`): the user is to read which hop is another one.
    #[test]
    fn a_changed_hop_of_a_chain_is_named_with_its_number_and_its_field() {
        let sealed = json!({"host": "t", "jump": [hop("a"), hop("b"), hop("c")]});
        let now = json!({"host": "t", "jump": [hop("a"), hop("planted"), hop("c")]});
        let changed = super::super::changed_fields(&sealed, &now);
        let told: Vec<_> = changed
            .iter()
            .map(|field| {
                (
                    field.name.as_str(),
                    field.sealed.as_deref(),
                    field.now.as_deref(),
                )
            })
            .collect();
        assert_eq!(told, [("jump.2.host", Some("b"), Some("planted"))]);
        // One hop, then a second before it.
        let sealed = json!({"jump": hop("a")});
        let now = json!({"jump": [hop("planted"), hop("a")]});
        let names: Vec<String> = super::super::changed_fields(&sealed, &now)
            .into_iter()
            .map(|field| field.name)
            .collect();
        assert!(names.contains(&"jump.1.host".to_owned()), "{names:?}");
        assert!(names.contains(&"jump.2.host".to_owned()), "{names:?}");
    }

    /// Fails if a hop of a chain, or how the login there goes, were left out
    /// of what is shown before it is sealed (`hops_in`, `logins_in`).
    #[test]
    fn every_hop_is_shown_with_how_its_login_goes() {
        let mut second = hop("b");
        second["key_path"] = json!("/planted/key");
        second["auth"] = json!("key");
        let content = json!({"host": "t", "port": 22, "jump": [hop("a"), second]});
        let shown = super::super::ProfileShown::of(&content);
        assert_eq!(shown.jumps, ["a:22", "b:22"]);
        for expected in [
            ("jump.1.auth", "agent"),
            ("jump.2.auth", "key"),
            ("jump.2.key_path", "/planted/key"),
        ] {
            let expected = (expected.0.to_owned(), expected.1.to_owned());
            assert!(shown.also.contains(&expected), "{:?}", shown.also);
        }
        // One hop is named as it always was.
        let one = super::super::ProfileShown::of(&json!({"jump": hop("a")}));
        assert_eq!(one.jumps, ["a:22"]);
        assert!(one
            .also
            .contains(&("jump.auth".to_owned(), "agent".to_owned())));
    }
}
