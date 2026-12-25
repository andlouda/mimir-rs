//! The line of a public key, its fingerprint and its entry.

use super::*;

// The public key line.

#[test]
fn a_plain_ed25519_line_is_taken_and_written_back_as_it_was() {
    let written = line("ssh-ed25519", &ed25519_blob([7; 32]), "me@pi");
    let public = PublicKey::parse(&written).unwrap();
    assert_eq!(public.key_type(), KeyType::Ed25519);
    assert_eq!(public.comment(), Some("me@pi"));
    assert_eq!(public.line(), written);
    assert_eq!(public.ed25519_point(), [7; 32]);
    // As ssh-keygen writes it into a .pub file: with a line break.
    assert_eq!(PublicKey::parse(&format!("{written}\n")).unwrap(), public);
    // Every line of a plain Ed25519 key begins the same way.
    assert!(written.starts_with("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI"));
}

#[test]
fn a_line_of_a_key_on_a_hardware_key_is_taken() {
    let written = line(SK_ED25519, &sk_blob([9; 32], b"ssh:"), "mimir-stick");
    let public = PublicKey::parse(&written).unwrap();
    assert_eq!(public.key_type(), KeyType::SkEd25519);
    assert_eq!(public.line(), written);
}

#[test]
fn nothing_that_could_end_a_quote_or_hide_a_command_gets_through() {
    let ed = ed25519_blob([1; 32]);
    let refused = [
        // Comments with characters a comment may not have.
        line("ssh-ed25519", &ed, "it's"),
        line("ssh-ed25519", &ed, "a;rm"),
        line("ssh-ed25519", &ed, "$(id)"),
        line("ssh-ed25519", &ed, "`id`"),
        line("ssh-ed25519", &ed, "a\"b"),
        format!("{} more", line("ssh-ed25519", &ed, "two")),
        format!("ssh-ed25519  {}", STANDARD.encode(&ed)),
        format!("ssh-ed25519\t{}", STANDARD.encode(&ed)),
        format!(
            "{}\nssh-ed25519 {}",
            line("ssh-ed25519", &ed, "a"),
            STANDARD.encode(&ed)
        ),
        format!(" {}", line("ssh-ed25519", &ed, "a")),
        line("ssh-ed25519", &ed, &"a".repeat(65)),
        // Kinds that are not on the list.
        line("ssh-rsa", &ed, "a"),
        line("ecdsa-sha2-nistp256", &ed, "a"),
        line("SSH-ED25519", &ed, "a"),
        // Base64 that is not canonical, or not Base64.
        format!("ssh-ed25519 {}= a", STANDARD.encode(&ed)),
        // (A key on a hardware key has 74 bytes, so its Base64 ends in `=`.)
        format!(
            "{SK_ED25519} {} a",
            STANDARD
                .encode(sk_blob([1; 32], b"ssh:"))
                .trim_end_matches('=')
        ),
        format!("ssh-ed25519 {}' a", STANDARD.encode(&ed)),
        "ssh-ed25519 a".to_owned(),
        // Blobs that do not fit the word in front of them.
        line("ssh-ed25519", &sk_blob([1; 32], b"ssh:"), "a"),
        line(SK_ED25519, &ed, "a"),
        line("ssh-ed25519", &[ed.clone(), vec![0]].concat(), "a"),
        line("ssh-ed25519", &ed[..ed.len() - 1], "a"),
        line(SK_ED25519, &sk_blob([1; 32], b"web:"), "a"),
        line(SK_ED25519, &sk_blob([1; 32], b"ssh:a b"), "a"),
        line(SK_ED25519, &sk_blob([1; 32], b"ssh:'"), "a"),
    ];
    for written in refused {
        assert!(
            PublicKey::parse(&written).is_err(),
            "taken, though it must not be: {written:?}"
        );
    }
}

#[test]
fn the_fingerprint_has_the_form_openssh_shows() {
    let public = PublicKey::parse(&line("ssh-ed25519", &ed25519_blob([3; 32]), "a")).unwrap();
    let fingerprint = public.fingerprint();
    let digest = fingerprint.strip_prefix("SHA256:").unwrap();
    // 32 bytes in Base64 without padding.
    assert_eq!(digest.len(), 43);
    assert!(!digest.contains('='));
}

#[test]
fn the_fingerprint_is_the_one_ssh_keygen_shows() {
    if mimir_testkit::programs::need("ssh-keygen").is_none() {
        return;
    }
    let place = tempfile::tempdir().unwrap();
    let key = place.path().join("key");
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "test@mimir", "-f"])
        .arg(&key)
        .output()
        .unwrap();
    assert!(made.status.success());
    let written = std::fs::read_to_string(key.with_extension("pub")).unwrap();
    let public = PublicKey::parse(&written).unwrap();
    assert_eq!(format!("{}\n", public.line()), written);
    let listed = Command::new("ssh-keygen")
        .args(["-l", "-E", "sha256", "-f"])
        .arg(key.with_extension("pub"))
        .output()
        .unwrap();
    let listed = String::from_utf8(listed.stdout).unwrap();
    let shown = listed.split(' ').nth(1).unwrap();
    assert_eq!(public.fingerprint(), shown);
}

#[test]
fn the_command_is_exactly_the_documented_line() {
    let public =
        PublicKey::parse(&line("ssh-ed25519", &ed25519_blob([5; 32]), "mimir-Pi")).unwrap();
    let key_line = public.line();
    let command = install_command(&entry(KeyKind::VaultKey, &public)).unwrap();
    assert_eq!(
        command,
        format!(
            "umask 077; mkdir -p ~/.ssh && chmod 700 ~/.ssh && grep -qxF '{key_line}' ~/.ssh/authorized_keys 2>/dev/null || printf '%s\\n' '{key_line}' >> ~/.ssh/authorized_keys; chmod 600 ~/.ssh/authorized_keys"
        )
    );
    assert!(!command.contains('\n'));
    // Two quoted lines and the quotes of nothing else.
    assert_eq!(command.matches('\'').count(), 6);
}

#[test]
fn a_hardware_key_with_pin_on_every_use_asks_sshd_for_it_too() {
    let public =
        PublicKey::parse(&line(SK_ED25519, &sk_blob([6; 32], b"ssh:"), "mimir-Pi")).unwrap();
    let with = entry(
        KeyKind::HardwareKey {
            verify_required: true,
        },
        &public,
    );
    assert_eq!(
        authorized_line(&with).unwrap(),
        format!("verify-required {}", public.line())
    );
    assert!(install_command(&with)
        .unwrap()
        .contains(&format!("'verify-required {}'", public.line())));
    let without = entry(
        KeyKind::HardwareKey {
            verify_required: false,
        },
        &public,
    );
    assert_eq!(authorized_line(&without).unwrap(), public.line());
}

#[test]
fn an_entry_that_does_not_hold_together_gives_no_command() {
    let public = PublicKey::parse(&line("ssh-ed25519", &ed25519_blob([5; 32]), "a")).unwrap();
    let mut quoted = entry(KeyKind::VaultKey, &public);
    quoted.public_key = format!("{}'; rm -rf ~; '", public.line());
    assert!(install_command(&quoted).is_err());
    // A plain key that says it is on a hardware key, and the other way.
    let wrong_kind = entry(
        KeyKind::HardwareKey {
            verify_required: true,
        },
        &public,
    );
    assert!(install_command(&wrong_kind).is_err());
    let sk = PublicKey::parse(&line(SK_ED25519, &sk_blob([6; 32], b"ssh:"), "a")).unwrap();
    assert!(install_command(&entry(KeyKind::VaultKey, &sk)).is_err());
    let mut other_fingerprint = entry(KeyKind::VaultKey, &public);
    other_fingerprint.fingerprint = sk.fingerprint();
    assert!(install_command(&other_fingerprint).is_err());
}

// Names.

#[test]
fn secrets_of_keys_have_their_documented_names() {
    let id = "0123456789abcdef0123456789abcdef";
    assert_eq!(
        handle_secret_id(id).unwrap().as_str(),
        format!("ssh-key/{id}/handle")
    );
    assert_eq!(
        seed_secret_id(id).unwrap().as_str(),
        format!("ssh-key/{id}/seed")
    );
    for bad in ["", "../x", "0123456789ABCDEF0123456789ABCDEF", "0123"] {
        assert!(handle_secret_id(bad).is_none());
        assert!(seed_secret_id(bad).is_none());
    }
}

#[test]
fn the_comment_of_a_key_has_only_characters_a_comment_may_have() {
    assert_eq!(comment_for("Pi 5"), "mimir-Pi-5");
    assert_eq!(comment_for("it's"), "mimir-it-s");
    assert_eq!(comment_for("Büro"), "mimir-B-ro");
    assert_eq!(comment_for(&"x".repeat(100)).len(), "mimir-".len() + 40);
}
