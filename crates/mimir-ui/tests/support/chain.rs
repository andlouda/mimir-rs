//! A way through three jump hosts with stored secrets, for the tests of it
//! (`askpass_chain.rs`, `askpass_chain_shell.rs`): beside `support/askpass.rs`,
//! which the file that includes this one has as `support`.

use mimir_proto::ssh::{SshAuth, SshJump, SshProfile};
use mimir_proto::{Request, SecretSlot, SecretText};

use super::support::*;

/// Four servers: three hops and the host, each with a passphrase of its own.
pub fn servers() -> Option<Vec<Server>> {
    (1..=4)
        .map(|number| Server::start(&format!("the made-up passphrase of server {number}")))
        .collect()
}

/// The host knows the keys of these servers, but for the one at `changed`,
/// for which it knows another key.
pub fn know(servers: &[Server], changed: Option<usize>) {
    let known: String = servers
        .iter()
        .enumerate()
        .map(|(index, server)| {
            let key = if changed == Some(index) {
                "user_key.pub"
            } else {
                "host_key.pub"
            };
            let key = std::fs::read_to_string(server.path(key)).unwrap();
            let mut words = key.split_whitespace();
            let (kind, key) = (words.next().unwrap(), words.next().unwrap());
            format!("[127.0.0.1]:{} {kind} {key}\n", server.port)
        })
        .collect();
    std::fs::write(servers[3].path("known_hosts"), known).unwrap();
}

/// The profile through all three hops, stored with every passphrase.
pub async fn stored(mimir: &Mimir, servers: &[Server]) -> SshProfile {
    let jumps = servers[..3].iter().zip(1..).map(|(server, slot)| SshJump {
        host: "127.0.0.1".to_owned(),
        port: server.port,
        user: String::new(),
        auth: SshAuth::Key,
        key_path: server.path("user_key").to_string_lossy().into_owned(),
        slot,
    });
    let profile = SshProfile {
        jumps: jumps.collect(),
        ..servers[3].profile(false)
    };
    let profile = stored_with_secret(mimir, profile, &servers[3].passphrase).await;
    for (server, slot) in servers[..3].iter().zip(1..) {
        let request = Request::StoreSecret {
            profile: profile.id.clone(),
            slot: SecretSlot::of_jump(slot),
            secret: SecretText::new(server.passphrase.clone()),
        };
        done(&mimir.core, request).await;
    }
    profile
}

pub fn logins(servers: &[Server]) -> Vec<usize> {
    servers.iter().map(Server::logins).collect()
}
