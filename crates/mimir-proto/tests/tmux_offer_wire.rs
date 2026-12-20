//! The JSON form of the offer to install tmux on a host. Clients outside
//! this repository rely on it, so a change here is a change of the
//! interface.

use mimir_proto::{PackageManager, PaneId, Request, Response, TmuxLack, TmuxOffer};
use serde_json::{json, Value};

fn request(value: Value) -> Result<Request, serde_json::Error> {
    serde_json::from_value(value)
}

fn as_json<T: serde::Serialize>(message: &T) -> Value {
    serde_json::to_value(message).unwrap()
}

#[test]
fn the_requests_name_their_pane() {
    assert_eq!(
        request(json!({"type": "tmux_offer", "pane": 3})).unwrap(),
        Request::TmuxOffer { pane: PaneId(3) }
    );
    assert_eq!(
        request(json!({"type": "install_tmux", "pane": 3})).unwrap(),
        Request::InstallTmux { pane: PaneId(3) }
    );
    assert_eq!(
        Request::TmuxOffer { pane: PaneId(3) }.pane(),
        Some(PaneId(3))
    );
    assert_eq!(
        Request::InstallTmux { pane: PaneId(4) }.pane(),
        Some(PaneId(4))
    );
}

#[test]
fn an_install_carries_no_command_of_the_asker() {
    // The core asks the host again; a command or an offer sent along is
    // refused, not ignored.
    assert!(request(json!({
        "type": "install_tmux",
        "pane": 3,
        "command": "rm -rf ~",
    }))
    .is_err());
    assert!(request(json!({"type": "install_tmux"})).is_err());
    assert!(request(json!({"type": "tmux_offer", "pane": 3, "host": "x"})).is_err());
}

#[test]
fn the_offer_says_what_is_missing_which_manager_and_the_command() {
    let offer = Response::TmuxOffer {
        offer: Some(TmuxOffer {
            kind: TmuxLack::Missing,
            manager: Some(PackageManager::Apt),
            command: Some("sudo apt-get install tmux".into()),
        }),
    };
    assert_eq!(
        as_json(&offer),
        json!({
            "type": "tmux_offer",
            "offer": {
                "kind": "missing",
                "manager": "apt",
                "command": "sudo apt-get install tmux",
            },
        })
    );
    let too_old = Response::TmuxOffer {
        offer: Some(TmuxOffer {
            kind: TmuxLack::TooOld,
            manager: None,
            command: None,
        }),
    };
    assert_eq!(
        as_json(&too_old),
        json!({
            "type": "tmux_offer",
            "offer": {"kind": "too_old", "manager": null, "command": null},
        })
    );
    assert_eq!(
        as_json(&Response::TmuxOffer { offer: None }),
        json!({"type": "tmux_offer", "offer": null})
    );
}

#[test]
fn every_manager_has_its_name() {
    for (manager, name) in [
        (PackageManager::Apt, "apt"),
        (PackageManager::Dnf, "dnf"),
        (PackageManager::Pacman, "pacman"),
        (PackageManager::Apk, "apk"),
    ] {
        assert_eq!(as_json(&manager), json!(name));
        let back: PackageManager = serde_json::from_value(json!(name)).unwrap();
        assert_eq!(back, manager);
    }
    assert!(serde_json::from_value::<PackageManager>(json!("zypper")).is_err());
}

#[test]
fn an_offer_with_fields_that_do_not_belong_is_refused() {
    let read = serde_json::from_value::<Response>(json!({
        "type": "tmux_offer",
        "offer": {"kind": "missing", "manager": "apt", "command": null, "host": "x"},
    }));
    assert!(read.is_err());
}
