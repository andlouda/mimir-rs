//! The workspace: which port forwards an AI client opened, as the window
//! tells the gate (`Ask::ForwardOfAClient`; finding L3 of the audit of the
//! control interface, 24 December 2026). The gate lets a client end
//! unasked only a forward the window still knows as a client's.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

/// What the window answers the gate about a forward.
fn of_a_client(setup: &mut Setup, profile: &str, local_port: u16) -> bool {
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    let profile = profile.to_owned();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(
                Ask::ForwardOfAClient {
                    profile,
                    local_port,
                    answer: reply,
                },
                window,
                cx,
            )
        });
    setup.cx.run_until_parked();
    answer.try_recv().expect("answered")
}

/// Fails if `Workspace::forwards_stand` or `forward_is_the_users` no
/// longer takes the mark away (`workspace/client_forwards.rs`): a forward
/// the user opened later on the same port would pass for the client's.
#[gpui::test]
fn a_forward_is_a_clients_until_it_is_ended_or_no_longer_stands(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    let profile = build_box().id;
    let add = || Tool::AddForward {
        profile: build_box().id,
        local_port: 8080,
        remote_host: None,
        remote_port: 80,
    };
    // Nobody opened anything: the user's, if there is one.
    assert!(!of_a_client(&mut setup, &profile, 8080));

    carry(&mut setup, add()).expect("opened");
    assert!(of_a_client(&mut setup, &profile, 8080));
    // Only that port of that profile.
    assert!(!of_a_client(&mut setup, &profile, 8081));
    assert!(!of_a_client(&mut setup, &staging().id, 8080));

    // The core lists it: it stands, and stays the client's.
    *setup.core.forwards.borrow_mut() = vec![PortForward {
        profile: profile.clone(),
        local_port: 8080,
        remote_host: "127.0.0.1".to_owned(),
        remote_port: 80,
    }];
    carry(&mut setup, Tool::ListForwards {}).expect("listed");
    assert!(of_a_client(&mut setup, &profile, 8080));

    // Its connection ended and the core lists it no more: whatever stands
    // on that port afterwards is not the client's.
    setup.core.forwards.borrow_mut().clear();
    carry(&mut setup, Tool::ListForwards {}).expect("listed");
    assert!(!of_a_client(&mut setup, &profile, 8080));

    // Ended by a call of a client: gone as well.
    carry(&mut setup, add()).expect("opened");
    assert!(of_a_client(&mut setup, &profile, 8080));
    let end = Tool::RemoveForward {
        profile: profile.clone(),
        local_port: 8080,
    };
    carry(&mut setup, end).expect("ended");
    assert!(!of_a_client(&mut setup, &profile, 8080));
}
