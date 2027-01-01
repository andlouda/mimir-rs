//! An agent is in front of a pane on a host, and a program of the user there
//! moves the socket of the hooks (finding M3 d of the review of
//! `43d38de9..c481c9e0`; `docs/SPEC.md`, "Der Agent fragt gerade selbst
//! etwas").

use mimir_proto::InFront;

use super::*;

/// Where an agent is installed that a host names by its file alone.
const INSTALLED: &str = ".codex/packages/standalone/releases/0.180.0/bin/codex";

impl Mimir {
    async fn front(&self, pane: PaneId) -> InFront {
        match self.request(Request::AgentInFront { pane }).await {
            Response::AgentInFront { front } => front,
            other => panic!("no answer about the agent: {other:?}"),
        }
    }
}

/// Every hook of the host asks by its own rules from then on, and tells
/// nobody. The production change this fails for: the core not asking the host
/// for the socket before it names an agent; or the socket coming back being
/// enough, while a dialog of that time may stand.
#[tokio::test]
async fn where_the_socket_on_the_host_was_moved_no_agent_is_named() {
    if !has_sender() {
        return;
    }
    let Some(server) = Server::start(false, "", "home") else {
        return;
    };
    let mut mimir = Mimir::start(&server, "one", None);
    let profile = mimir.store("runner", false).await;
    let profile = mimir
        .switch_on(&SshProfile {
            hooks_check: true,
            ..profile
        })
        .await;
    let pane = mimir.open(&profile).await;
    mimir
        .hooks_until(&profile, |hooks| hooks.forward == HostHooksForward::Up)
        .await;
    // Outside every place for temporary files: there no agent is installed.
    let place = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let agent = place.path().canonicalize().unwrap().join(INSTALLED);
    std::fs::create_dir_all(agent.parent().unwrap()).unwrap();
    std::fs::copy("/bin/sleep", &agent).unwrap();
    mimir
        .type_in(
            pane,
            &format!("stty raw -echo; exec '{}' 300\n", agent.display()),
        )
        .await;
    let is_agent = |front: &InFront| matches!(front, InFront::Agent(_));
    let mut front = InFront::Unknown;
    for _ in 0..100 {
        front = mimir.front(pane).await;
        if is_agent(&front) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(is_agent(&front), "{front:?}");

    let socket = mimir.socket_of(&profile);
    assert!(is_socket(&socket));
    let aside = socket.with_extension("aside");
    std::fs::rename(&socket, &aside).unwrap();
    std::fs::rename(&aside, &socket).unwrap();
    assert_eq!(mimir.front(pane).await, InFront::Unknown, "it was away");
    std::fs::rename(&socket, &aside).unwrap();
    assert_eq!(mimir.front(pane).await, InFront::Unknown, "it is away");
    mimir.stop().await;
}
