//! The JSON form of what the window and the core say about the hooks of
//! SSH hosts.

use mimir_proto::{
    HookSenderKind, HostFileAfter, HostHookEntry, HostHooks, HostHooksChange, HostHooksForward,
    HostHooksPlan, HostHooksProblem, HostSettingsFile, Request, Response,
};
use serde_json::{json, Value};

fn as_json<T: serde::Serialize>(message: &T) -> Value {
    serde_json::to_value(message).unwrap()
}

#[test]
fn the_requests_about_the_hooks_of_a_host_have_exactly_this_form() {
    let requests = [
        (
            Request::ListHostHooks {},
            json!({"type": "list_host_hooks"}),
        ),
        (
            Request::HostHooksFile {
                profile: "p".into(),
            },
            json!({"type": "host_hooks_file", "profile": "p"}),
        ),
        (
            Request::PlanHostHooks {
                profile: "p".into(),
                change: HostHooksChange::SetUp,
            },
            json!({"type": "plan_host_hooks", "profile": "p", "change": "set_up"}),
        ),
        (
            Request::ApplyHostHooks {
                profile: "p".into(),
                plan: "t".into(),
            },
            json!({"type": "apply_host_hooks", "profile": "p", "plan": "t"}),
        ),
    ];
    for (request, form) in requests {
        assert_eq!(as_json(&request), form);
        assert_eq!(serde_json::from_value::<Request>(form).unwrap(), request);
        // No pane: no request about hooks is one about a pane.
        assert_eq!(request.pane(), None);
    }
    // A field too many is refused.
    let more = json!({"type": "list_host_hooks", "profile": "p"});
    assert!(serde_json::from_value::<Request>(more).is_err());
}

#[test]
fn what_the_core_says_about_the_hooks_of_a_host_has_exactly_this_form() {
    let hooks = HostHooks {
        profile: "p".into(),
        switched_on: true,
        declined: false,
        connected: true,
        active: false,
        forward: HostHooksForward::Failed {
            problem: HostHooksProblem::ForwardRefused,
        },
        sender: Some(HookSenderKind::Python3),
        dropped: 3,
        lines: Default::default(),
        forwards_agent: false,
    };
    assert_eq!(
        as_json(&Response::HostHooksList {
            hosts: vec![hooks.clone()]
        }),
        json!({"type": "host_hooks_list", "hosts": [{
            "profile": "p",
            "switched_on": true,
            "declined": false,
            "connected": true,
            "active": false,
            "forward": {"state": "failed", "problem": "forward_refused"},
            "sender": "python3",
            "dropped": 3,
        }]})
    );
    let up = HostHooks {
        forward: HostHooksForward::Up,
        sender: None,
        ..hooks
    };
    assert_eq!(as_json(&up)["forward"], json!({"state": "up"}));
    assert_eq!(as_json(&up).get("sender"), None);
    // Written only where it is so, and read back.
    assert_eq!(as_json(&up).get("forwards_agent"), None);
    let forwards = HostHooks {
        forwards_agent: true,
        ..up.clone()
    };
    let written = as_json(&forwards);
    assert_eq!(written["forwards_agent"], json!(true));
    assert_eq!(
        serde_json::from_value::<HostHooks>(written).unwrap(),
        forwards
    );
    // Every reason has a fixed word of its own, and is read back from it.
    for (problem, word) in [
        (HostHooksProblem::NoHookServer, "no_hook_server"),
        (HostHooksProblem::NoSender, "no_sender"),
        (HostHooksProblem::DirectoryUnsafe, "directory_unsafe"),
        (HostHooksProblem::PathUnusable, "path_unusable"),
        (HostHooksProblem::ForwardRefused, "forward_refused"),
        (HostHooksProblem::NotConnected, "not_connected"),
        (HostHooksProblem::HostFailed, "host_failed"),
        (HostHooksProblem::SocketGone, "socket_gone"),
        (HostHooksProblem::SocketReplaced, "socket_replaced"),
        (HostHooksProblem::DeadlineRefused, "deadline_refused"),
    ] {
        let forward = HostHooksForward::Failed { problem };
        let form = json!({"state": "failed", "problem": word});
        assert_eq!(as_json(&forward), form);
        assert_eq!(
            serde_json::from_value::<HostHooksForward>(form).unwrap(),
            forward
        );
    }

    let file = HostSettingsFile {
        profile: "p".into(),
        path: "/home/dev/.claude/settings.json".into(),
        exists: false,
        problem: None,
        read_only: None,
        hooks: None,
        entries: vec![HostHookEntry {
            event: "Notification".into(),
            matcher: Some("idle_prompt".into()),
            on: false,
        }],
        claude_found: true,
    };
    assert_eq!(
        as_json(&file),
        json!({
            "profile": "p",
            "path": "/home/dev/.claude/settings.json",
            "exists": false,
            "entries": [{"event": "Notification", "matcher": "idle_prompt", "on": false}],
            "claude_found": true,
        })
    );
    let plan = HostHooksPlan {
        profile: "p".into(),
        token: "t".into(),
        change: HostHooksChange::Remove,
        path: "/home/dev/.claude/settings.json".into(),
        socket_directory: "/home/dev/.mimir-rs".into(),
        hooks_before: Some("{}".into()),
        hooks_after: None,
        file_after: HostFileAfter::Restored,
        checking: false,
        checking_mode: None,
        bar_rules: None,
        permissions_before: None,
        permissions_after: None,
        recording: None,
        recording_impossible: false,
        kept_rules: None,
        inventory: None,
    };
    let form = json!({
        "profile": "p",
        "token": "t",
        "change": "remove",
        "path": "/home/dev/.claude/settings.json",
        "socket_directory": "/home/dev/.mimir-rs",
        "hooks_before": "{}",
        "file_after": "restored",
    });
    assert_eq!(as_json(&plan), form);
    assert_eq!(serde_json::from_value::<HostHooksPlan>(form).unwrap(), plan);
}
