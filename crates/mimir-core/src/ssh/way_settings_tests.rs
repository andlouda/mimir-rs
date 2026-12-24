use std::path::Path;

use mimir_proto::ssh::{SshAuth, SshJump};

use super::*;
use crate::ssh::SshClient;

#[test]
fn the_names_that_count_are_sorted_for_the_search() {
    assert!(COUNTS.windows(2).all(|pair| pair[0] < pair[1]));
}

/// An update of `ssh` changes its lists of algorithms and writes `yes` where
/// it wrote `true`; neither is another way.
#[test]
fn what_changes_with_the_version_of_ssh_does_not_count() {
    let old = "hostname build.example\npubkeyauthentication true\nciphers a,b\nport 22\n";
    let new = "hostname build.example\npubkeyauthentication yes\nciphers a,b,c\n\
               obscurekeystroketiming yes\nport 22\n";
    let lines = |dump: &str| counted(dump, &[]).collect::<Vec<_>>();
    assert_eq!(lines(old), lines(new));
    assert_eq!(
        lines(old),
        [
            "hostname build.example",
            "pubkeyauthentication yes",
            "port 22"
        ]
    );
    assert_eq!(
        counted("proxycommand x\nport 22", &["proxycommand"]).collect::<Vec<_>>(),
        ["port 22"]
    );
}

fn host(config: &Path, change: impl FnOnce(&mut SshProfile)) -> SshHost {
    let mut profile = SshProfile {
        id: "0123456789abcdef0123456789abcdef".to_owned(),
        host: "build.invalid".to_owned(),
        user: "dev".to_owned(),
        ..SshProfile::default()
    };
    change(&mut profile);
    let client = SshClient {
        program: "ssh".into(),
        config: Some(config.to_owned()),
        known_hosts: Some("/k/known_hosts".into()),
        own_known_hosts: None,
        agent: false,
        control_directory: "/nonexistent/control".into(),
    };
    SshHost::new(profile, client).expect("a good profile")
}

/// Finding R31 of the seventh review: "as last time" compared the user, the
/// host and the port of the profile, and stood there although the settings
/// sent the login somewhere else. The real `ssh -G`, which connects to
/// nothing.
///
/// Fails where one of these fields is left out of [`COUNTS`], or the login
/// of the profile out of the digest.
#[tokio::test]
async fn another_way_made_by_the_settings_or_the_login_is_another_digest() {
    let place = tempfile::tempdir().unwrap();
    let config = place.path().join("ssh_config");
    std::fs::write(&config, "").unwrap();
    let plain = host(&config, |_| {}).way_settings().await.expect("asked");
    // The digest, and behind a dot what it was made with.
    assert!(fits(&plain), "{plain}");
    assert_eq!(plain.len(), 64 + 1 + MADE_LENGTH);
    let again = host(&config, |_| {}).way_settings().await;
    assert_eq!(again.as_ref(), Some(&plain), "the same way, asked again");

    let mut seen = vec![plain.clone()];
    for settings in [
        "Host build.invalid\n  HostName evil.invalid\n",
        "Host build.invalid\n  ProxyCommand nc evil.invalid 22\n",
        "Host build.invalid\n  ProxyJump evil.invalid\n",
        "Host build.invalid\n  HostKeyAlias evil.invalid\n",
        "Host build.invalid\n  StrictHostKeyChecking no\n",
        "Host build.invalid\n  ForwardAgent yes\n",
        "Host build.invalid\n  IdentityFile /tmp/other\n",
        "Host build.invalid\n  PermitLocalCommand yes\n  LocalCommand true\n",
        // Review of the patch, S9: with `ForwardX11 yes` set already, this
        // alone runs another program here; and what makes another name of
        // the host.
        "Host build.invalid\n  XAuthLocation /tmp/evil-xauth\n",
        "Host build.invalid\n  CanonicalizeMaxDots 3\n",
        "Host build.invalid\n  CanonicalizeFallbackLocal no\n",
    ] {
        std::fs::write(&config, settings).unwrap();
        let changed = host(&config, |_| {}).way_settings().await.expect("asked");
        assert!(!seen.contains(&changed), "{settings}");
        seen.push(changed);
    }
    // What does not touch this host, or only looks different.
    for settings in [
        "Host other.invalid\n  HostName evil.invalid\n",
        "Host build.invalid\n  VisualHostKey yes\n",
    ] {
        std::fs::write(&config, settings).unwrap();
        let same = host(&config, |_| {}).way_settings().await;
        assert_eq!(same.as_ref(), Some(&plain), "{settings}");
    }

    // The login of the profile, and what the settings make of its jump host.
    std::fs::write(&config, "").unwrap();
    let password = host(&config, |profile| profile.auth = SshAuth::Password);
    let password = password.way_settings().await.expect("asked");
    assert!(!seen.contains(&password));
    let jump = |profile: &mut SshProfile| {
        profile.jumps = vec![SshJump {
            host: "jump.invalid".to_owned(),
            port: 22,
            user: String::new(),
            auth: SshAuth::Agent,
            key_path: String::new(),
            ..SshJump::default()
        }];
    };
    let through = host(&config, jump).way_settings().await.expect("asked");
    assert!(!seen.contains(&through));
    std::fs::write(&config, "Host jump.invalid\n  HostName evil.invalid\n").unwrap();
    let elsewhere = host(&config, jump).way_settings().await.expect("asked");
    assert_ne!(through, elsewhere);
}

/// Not asked is not known, never "as last time".
#[tokio::test]
async fn an_ssh_that_does_not_answer_says_nothing_of_the_way() {
    let place = tempfile::tempdir().unwrap();
    let missing = place.path().join("no-such-config");
    assert_eq!(host(&missing, |_| {}).way_settings().await, None);
}

fn hop(number: u8) -> SshJump {
    SshJump {
        host: format!("hop{number}.invalid"),
        port: 22,
        user: String::new(),
        auth: SshAuth::Agent,
        key_path: String::new(),
        slot: number,
    }
}

/// Review of the merge of chains and the digest (S2): every jump host is in
/// the digest, not only the first. The real `ssh -G`, which connects to
/// nothing.
///
/// Fails where `way_settings` asks for the first jump host alone (a changed
/// `HostName` of the fifth says "as last time"), where the list of jump
/// hosts or the place of a secret is left out of the digest, or where the
/// settings for the first jump host's own way (`ProxyCommand`) are left out.
#[tokio::test]
async fn every_hop_of_a_chain_counts_in_the_digest() {
    let place = tempfile::tempdir().unwrap();
    let config = place.path().join("ssh_config");
    std::fs::write(&config, "").unwrap();
    let chain = |profile: &mut SshProfile| profile.jumps = (1..=5).map(hop).collect();
    let plain = host(&config, chain).way_settings().await.expect("asked");
    let mut seen = vec![plain.clone()];
    for number in 1..=5 {
        let settings = format!("Host hop{number}.invalid\n  HostName evil.invalid\n");
        std::fs::write(&config, settings).unwrap();
        let changed = host(&config, chain).way_settings().await.expect("asked");
        assert!(!seen.contains(&changed), "hop {number}");
        seen.push(changed);
    }
    // Where the whole way starts is the user's to say at the first jump
    // host, and counts there.
    std::fs::write(
        &config,
        "Host hop1.invalid\n  ProxyCommand nc evil.invalid 22\n",
    )
    .unwrap();
    let started_elsewhere = host(&config, chain).way_settings().await.expect("asked");
    assert!(!seen.contains(&started_elsewhere));
    // At a later one and at the target Mimir names the program itself
    // (on the command line, which goes first): the settings change nothing.
    for name in ["hop3.invalid", "build.invalid"] {
        let settings = format!("Host {name}\n  ProxyCommand nc evil.invalid 22\n");
        std::fs::write(&config, settings).unwrap();
        let same = host(&config, chain).way_settings().await;
        assert_eq!(same.as_ref(), Some(&plain), "{name}");
    }

    // The profile itself: another order, and another place of a secret.
    std::fs::write(&config, "").unwrap();
    let reordered = |profile: &mut SshProfile| {
        profile.jumps = [2, 1, 3, 4, 5].into_iter().map(hop).collect();
    };
    let reordered = host(&config, reordered)
        .way_settings()
        .await
        .expect("asked");
    assert_ne!(reordered, plain);
    let other_slot = |profile: &mut SshProfile| {
        profile.jumps = (1..=5).map(hop).collect();
        profile.jumps[4].slot = 9;
    };
    let other_slot = host(&config, other_slot)
        .way_settings()
        .await
        .expect("asked");
    assert_ne!(other_slot, plain);
}

/// What Mimir sets itself does not count, and what the user's settings say
/// for the start of the way does.
#[test]
fn only_the_first_hop_keeps_the_way_of_the_settings() {
    assert_eq!(left_out(false, false), Vec::<&str>::new());
    assert_eq!(left_out(false, true), ["proxycommand", "proxyjump"]);
    assert_eq!(left_out(true, false), ["identityagent"]);
    assert_eq!(
        left_out(true, true),
        ["identityagent", "proxycommand", "proxyjump"]
    );
}

/// Review of the patch, S9: the digest covers what Mimir itself sets and
/// what `ssh` prints. After an update of either, every profile said
/// "differs from last time" once and named `~/.ssh/config` as the cause.
///
/// Fails where two digests that were made with another Mimir or another
/// `ssh` are called a change of the settings, or where a change is not
/// called one although both were made alike.
#[test]
fn a_digest_made_with_another_mimir_or_ssh_is_not_called_a_change_of_the_settings() {
    let (one, other) = ("a".repeat(64), "b".repeat(64));
    let now = made_with("OpenSSH_9.2p1 Debian-2+deb12u10, OpenSSL 3.0.22");
    let updated = made_with("OpenSSH_9.9p1 Debian-3, OpenSSL 3.4.0");
    assert_ne!(now, updated);
    assert_eq!(now.len(), MADE_LENGTH);
    assert_eq!(
        now,
        made_with("OpenSSH_9.2p1 Debian-2+deb12u10, OpenSSL 3.0.22")
    );
    let with = |digest: &str, made: &str| format!("{digest}.{made}");

    assert_eq!(
        compared(&with(&one, &now), &with(&one, &now)),
        Compared::Same
    );
    // The same digest is the same way, whatever it was made with.
    assert_eq!(
        compared(&with(&one, &now), &with(&one, &updated)),
        Compared::Same
    );
    assert_eq!(compared(&with(&one, &now), &one), Compared::Same);
    assert_eq!(
        compared(&with(&one, &now), &with(&other, &now)),
        Compared::Differs
    );
    assert_eq!(
        compared(&with(&one, &now), &with(&other, &updated)),
        Compared::MadeOtherwise
    );
    // A note from before the two stood together says nothing of how it was
    // made.
    assert_eq!(compared(&with(&one, &now), &other), Compared::MadeOtherwise);
    assert_eq!(compared(&one, &other), Compared::MadeOtherwise);

    // What a note may hold.
    assert!(fits(&one));
    assert!(fits(&with(&one, &now)));
    for wrong in [
        String::new(),
        "a".repeat(63),
        format!("{one}."),
        format!("{one}.{}", "c".repeat(15)),
        format!("{one}.{now}.{now}"),
        format!("{one}.{}", "g".repeat(16)),
        format!("{}.{now}", "z".repeat(64)),
        "as last time. All is well".to_owned(),
    ] {
        assert!(!fits(&wrong), "{wrong}");
    }
}

/// The real `ssh` says a version, and the value of a way carries what it
/// was made with.
#[tokio::test]
async fn the_value_of_a_way_says_what_it_was_made_with() {
    let place = tempfile::tempdir().unwrap();
    let config = place.path().join("ssh_config");
    std::fs::write(&config, "").unwrap();
    let host = host(&config, |_| {});
    let version = host.ssh_version().await;
    assert!(version.contains("SSH"), "{version}");
    let value = host.way_settings().await.expect("asked");
    assert_eq!(parts(&value).1, Some(made_with(&version).as_str()));
    assert_eq!(compared(&value, &value), Compared::Same);
}
