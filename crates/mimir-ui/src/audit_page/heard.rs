//! What the page "Log" says for the entries of the hooks and of the logins,
//! whose words the log keeps as codes (`mimir_core::audit::HOOK_EVENTS`,
//! `HOOK_CHECK` and `ACCEPTED_EVENTS`). They stood on the page as they are in
//! the file, in neither language.

/// The text for a word of a hook of Claude Code; `None` for any other word.
pub(super) fn hook_key(word: &str) -> Option<&'static str> {
    Some(match word {
        "hook_session_start" => "audit.tool_hook_session_start",
        "hook_session_end" => "audit.tool_hook_session_end",
        "hook_user_prompt_submit" => "audit.tool_hook_user_prompt_submit",
        "hook_pre_tool_use" => "audit.tool_hook_pre_tool_use",
        "hook_post_tool_use" => "audit.tool_hook_post_tool_use",
        "hook_post_tool_use_failure" => "audit.tool_hook_post_tool_use_failure",
        "hook_permission_request" => "audit.tool_hook_permission_request",
        "hook_notification" => "audit.tool_hook_notification",
        "hook_stop" => "audit.tool_hook_stop",
        "hook_subagent_start" => "audit.tool_hook_subagent_start",
        "hook_subagent_stop" => "audit.tool_hook_subagent_stop",
        "hook_pre_compact" => "audit.tool_hook_pre_compact",
        "hook_record" => "audit.tool_hook_record",
        "record_dropped" => "audit.tool_record_dropped",
        "hook_invalid" => "audit.tool_hook_invalid",
        mimir_core::audit::HOOK_CHECK => "audit.tool_hook_check",
        _ => return None,
    })
}

/// The text for what became known of the key a host accepted; `None` for any
/// other word.
pub(super) fn accepted_key(word: &str) -> Option<&'static str> {
    Some(match word {
        "login_key_accepted" => "audit.tool_login_key_accepted",
        "login_without_key" => "audit.tool_login_without_key",
        "login_key_not_known" => "audit.tool_login_key_not_known",
        _ => return None,
    })
}
