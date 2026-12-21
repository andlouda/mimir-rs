//! Port forwards between the window and the core: their JSON form, and the
//! one rule for what a forward may name (`docs/SPEC.md`, "Port-Weiterleitung").

use mimir_proto::{
    forward_host_fits, forward_problem, ForwardProblem, PortForward, Request, Response,
    FORWARD_BIND, FORWARD_DEFAULT_HOST, FORWARD_LOWEST_LOCAL_PORT, MAX_FORWARDS_PER_PROFILE,
    MAX_FORWARD_HOST,
};
use serde_json::{json, Value};

const PROFILE: &str = "0123456789abcdef0123456789abcdef";

fn as_json<T: serde::Serialize>(message: &T) -> Value {
    serde_json::to_value(message).unwrap()
}

fn forward(local_port: u16, remote_host: &str, remote_port: u16) -> PortForward {
    PortForward {
        profile: PROFILE.to_owned(),
        local_port,
        remote_host: remote_host.to_owned(),
        remote_port,
    }
}

#[test]
fn the_limits_are_those_of_the_specification() {
    // Only the loopback of this machine, by its IPv4 address: `localhost`
    // could mean `::1` as well.
    assert_eq!(FORWARD_BIND, "127.0.0.1");
    assert_eq!(FORWARD_DEFAULT_HOST, "localhost");
    // Below 1024 only root may listen.
    assert_eq!(FORWARD_LOWEST_LOCAL_PORT, 1024);
    assert_eq!(MAX_FORWARD_HOST, 253);
    assert_eq!(MAX_FORWARDS_PER_PROFILE, 16);
}

#[test]
fn the_requests_and_answers_about_forwards_have_exactly_this_form() {
    let requests = [
        (Request::ListForwards {}, json!({"type": "list_forwards"})),
        (
            Request::AddForward {
                forward: forward(3000, "localhost", 3000),
            },
            json!({"type": "add_forward", "forward": {
                "profile": PROFILE, "local_port": 3000,
                "remote_host": "localhost", "remote_port": 3000,
            }}),
        ),
        (
            Request::RemoveForward {
                profile: PROFILE.to_owned(),
                local_port: 3000,
            },
            json!({"type": "remove_forward", "profile": PROFILE, "local_port": 3000}),
        ),
    ];
    for (request, wire) in requests {
        assert_eq!(as_json(&request), wire);
        assert_eq!(serde_json::from_value::<Request>(wire).unwrap(), request);
        // A forward belongs to a profile, never to a pane.
        assert_eq!(request.pane(), None);
    }

    let answers = [
        (
            Response::Forwards {
                forwards: vec![forward(3000, "localhost", 3000)],
            },
            json!({"type": "forwards", "forwards": [{
                "profile": PROFILE, "local_port": 3000,
                "remote_host": "localhost", "remote_port": 3000,
            }]}),
        ),
        (
            Response::ForwardRefused {
                problem: ForwardProblem::NotConnected,
            },
            json!({"type": "forward_refused", "problem": "not_connected"}),
        ),
    ];
    for (answer, wire) in answers {
        assert_eq!(as_json(&answer), wire);
        assert_eq!(serde_json::from_value::<Response>(wire).unwrap(), answer);
    }
    // There is no field for an address to listen on.
    let bound = json!({"type": "add_forward", "forward": {
        "profile": PROFILE, "local_port": 3000, "remote_host": "localhost",
        "remote_port": 3000, "bind": "0.0.0.0",
    }});
    assert!(serde_json::from_value::<Request>(bound).is_err());
}

#[test]
fn every_reason_a_forward_is_refused_has_its_word() {
    let words = [
        (ForwardProblem::UnknownProfile, "unknown_profile"),
        (ForwardProblem::NotConnected, "not_connected"),
        (ForwardProblem::NotSupported, "not_supported"),
        (ForwardProblem::LocalPort, "local_port"),
        (ForwardProblem::RemotePort, "remote_port"),
        (ForwardProblem::RemoteHost, "remote_host"),
        (ForwardProblem::PortTaken, "port_taken"),
        (ForwardProblem::TooMany, "too_many"),
        (ForwardProblem::Refused, "refused"),
        (ForwardProblem::NotForwarded, "not_forwarded"),
    ];
    for (problem, word) in words {
        assert_eq!(as_json(&problem), json!(word));
    }
}

#[test]
fn a_forward_of_the_usual_kind_has_no_problem() {
    for good in [
        forward(3000, "localhost", 3000),
        forward(1024, "localhost", 1),
        forward(65535, "127.0.0.1", 65535),
        forward(8080, "dev-box.internal", 80),
        forward(5173, "Web-1.example.org", 5173),
    ] {
        assert_eq!(forward_problem(&good), None, "{good:?}");
    }
}

#[test]
fn ports_a_forward_may_not_have_are_named_as_such() {
    // Here: below 1024 only root may listen, and 0 is no port.
    for port in [0, 1, 22, 80, 443, 1023] {
        assert_eq!(
            forward_problem(&forward(port, "localhost", 3000)),
            Some(ForwardProblem::LocalPort),
            "{port}"
        );
    }
    // There: 0 is no port; every other one may be reached.
    assert_eq!(
        forward_problem(&forward(3000, "localhost", 0)),
        Some(ForwardProblem::RemotePort)
    );
}

#[test]
fn a_host_that_ssh_or_a_shell_could_read_as_something_else_is_refused() {
    let longest_label = "a".repeat(63);
    let too_long_label = "a".repeat(64);
    let longest = [longest_label.as_str(); 4].join(".")[..MAX_FORWARD_HOST].to_owned();
    let too_long = format!("{longest}a");
    assert!(forward_host_fits("localhost"));
    assert!(forward_host_fits("127.0.0.1"));
    assert!(forward_host_fits(&longest_label));
    assert!(forward_host_fits(&longest));
    for bad in [
        "",
        // An option of ssh, or a part of one.
        "-oProxyCommand=sh",
        "-x",
        "host-",
        // What would end the argument of `-L` or go to a shell.
        "host:22",
        "a b",
        "a\tb",
        "a\nb",
        "evil;rm",
        "$(reboot)",
        "`id`",
        "a/b",
        "a@b",
        "a,b",
        "*",
        // IPv6 would need brackets in the argument of `-L`.
        "::1",
        "[::1]",
        // No empty part, no dot at the start.
        "a..b",
        ".a",
        // Only plain letters.
        "hüst",
        "ｈost",
    ] {
        assert!(!forward_host_fits(bad), "{bad:?}");
        assert_eq!(
            forward_problem(&forward(3000, bad, 3000)),
            Some(ForwardProblem::RemoteHost),
            "{bad:?}"
        );
    }
    assert!(!forward_host_fits(&too_long_label));
    assert!(!forward_host_fits(&too_long));
}
