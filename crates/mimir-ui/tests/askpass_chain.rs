//! A way through several jump hosts with stored secrets, the whole way with
//! the built program (`docs/SPEC.md`, "Ketten von Jump Hosts"): servers of
//! the test on 127.0.0.1 with throwaway keys, one for each hop and one for
//! the host.

#[path = "support/chain.rs"]
mod chain;
#[path = "support/askpass.rs"]
mod support;

use mimir_proto::ssh::{ConnectFailure, HopAt, KeyToldBy};
use mimir_proto::{Exit, Request, Response, SecretSlot};

use chain::*;
use support::*;

/// Fails if the helper of a hop were not recognised as that hop's
/// (`LoginHops`, `Hop::away`): then a passphrase is asked for in the pane.
#[tokio::test]
async fn every_hop_of_a_chain_gets_its_own_stored_secret_without_a_question() {
    let Some(servers) = servers() else {
        return;
    };
    know(&servers, None);
    let mut mimir = mimir_for(&servers[3]);
    let profile = stored(&mimir, &servers).await;

    let pane = open_on_host(&mimir.core, &profile.id).await;
    let (said, ended) = until_there(&mut mimir.events, pane).await;

    assert_eq!(ended, None, "{said}");
    assert!(!said.contains("Enter passphrase"), "{said}");
    assert_eq!(logins(&servers), [1, 1, 1, 1]);
    assert_eq!(mimir.logged(), vec![given(&profile.id); 4]);
}

/// Fails if a changed key at a hop did not end the whole way, if a secret
/// went out for it or for anything behind it, or if the key were not handed
/// over by the `ssh` of that hop (`HopLogin`, `handed_key::away_of`).
#[tokio::test]
async fn a_changed_key_at_hop_2_stops_the_chain_and_names_the_hop() {
    let Some(servers) = servers() else {
        return;
    };
    know(&servers, Some(1));
    let mut mimir = mimir_for(&servers[3]);
    let profile = stored(&mimir, &servers).await;

    let pane = open_on_host(&mimir.core, &profile.id).await;
    let failure = unreached(&mut mimir.events, pane).await;
    let ConnectFailure::HostKeyChanged {
        fingerprint: Some(_),
        told_by: KeyToldBy::Handed,
        hop,
    } = failure
    else {
        panic!("{failure:?}");
    };
    let expected = HopAt {
        number: 2,
        host: "127.0.0.1".to_owned(),
    };
    assert_eq!(hop, Some(expected));
    let (_, ended) = until_there(&mut mimir.events, pane).await;
    assert!(matches!(ended, Some(Exit::Code(code)) if code != 0));
    assert_eq!(logins(&servers), [1, 0, 0, 0]);
    assert_eq!(mimir.logged(), [given(&profile.id)]);
    // The guided way out is about that hop.
    let answer = mimir.core.request(Request::ChangedHostKey { pane }).await;
    let Response::ChangedHostKey { host, .. } = answer else {
        panic!("{answer:?}");
    };
    assert_eq!(host, format!("[127.0.0.1]:{}", servers[1].port));
}

/// Fails if a removed hop left its secret behind (`forget_gone_hops`): a hop
/// that comes later would find it.
#[tokio::test]
async fn a_hop_that_is_removed_takes_its_secret_along_and_a_moved_one_keeps_its() {
    let Some(servers) = servers() else {
        return;
    };
    let mimir = mimir_for(&servers[3]);
    let mut profile = stored(&mimir, &servers).await;
    // The last hop first, and the second one gone.
    let last = profile.jumps.remove(2);
    profile.jumps.remove(1);
    profile.jumps.insert(0, last);
    let request = Request::SaveProfile {
        profile: Box::new(profile),
    };
    let saved = mimir.core.request(request).await;
    assert!(matches!(saved, Response::ProfileSaved { .. }), "{saved:?}");
    let Response::Vault { kept, .. } = mimir.core.request(Request::Vault {}).await else {
        panic!("no answer about the vault");
    };
    let slots: Vec<SecretSlot> = kept.iter().map(|kept| kept.slot).collect();
    assert_eq!(
        slots,
        [SecretSlot::Login, SecretSlot::Jump, SecretSlot::Hop(3)]
    );
}
