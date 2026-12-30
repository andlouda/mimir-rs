//! What an agent hears while the user is asked about its call
//! (`docs/SPEC.md`, "Automodus eines Panes", "Ein Aufruf, der fragt, sagt
//! das sofort").
//!
//! A tool call of MCP has one result, and it comes with the user's answer.
//! Before it a server may send `notifications/progress`, but only to a client
//! that put a `progressToken` into its request. So one that did gets one such
//! notice, the moment Mimir puts its call to the user. A client without the
//! token waits as it did; the description of the tool said so before.

use serde_json::{json, Map, Value};

/// The notification that says how far a request is, as every revision this
/// server speaks has it; `message` since 2025-03-26, and an older client
/// skips what it does not know.
const PROGRESS: &str = "notifications/progress";

/// The token of a request, if the client wants to hear of it: a string or a
/// number, as the client chose it.
pub(super) fn token_of(params: Option<&Map<String, Value>>) -> Option<Value> {
    let token = params?.get("_meta")?.get("progressToken")?;
    (token.is_string() || token.is_number()).then(|| token.clone())
}

/// The notice that the user is asked, in fixed words with the number of the
/// pane the call names.
pub(super) fn notice(token: &Value, pane: Option<u64>) -> Value {
    let place = match pane {
        Some(pane) => format!("about this call for pane {pane}"),
        None => "about this call".to_owned(),
    };
    let on_there = match pane {
        Some(_) => " There the user can also switch on auto mode for this pane, and its commands \
             run without a question then, all but a fixed list.",
        None => "",
    };
    let message = format!(
        "Mimir is asking the user {place}. The call waits for the answer in Mimir's window: tell \
         the user, who may not have seen it.{on_there}"
    );
    json!({
        "jsonrpc": "2.0",
        "method": PROGRESS,
        "params": {"progressToken": token, "progress": 0, "message": message},
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The production change this fails for: a notice for a client that did
    /// not ask for one, or with another token than its own.
    #[test]
    fn only_a_request_with_a_token_gets_a_notice_and_with_that_token() {
        let request = |value: Value| value.as_object().cloned();
        for none in [
            json!({}),
            json!({"_meta": {}}),
            json!({"_meta": {"progressToken": null}}),
            json!({"_meta": {"progressToken": {"a": 1}}}),
        ] {
            assert_eq!(token_of(request(none).as_ref()), None);
        }
        assert_eq!(token_of(None), None);
        let token = token_of(request(json!({"_meta": {"progressToken": 7}})).as_ref());
        assert_eq!(token, Some(json!(7)));
        let told = notice(&json!(7), Some(3));
        assert_eq!(told["method"], PROGRESS);
        assert_eq!(told["params"]["progressToken"], 7);
        assert!(told.get("id").is_none());
        let message = told["params"]["message"].as_str().unwrap();
        assert!(message.contains("pane 3") && message.contains("auto mode"));
    }
}
