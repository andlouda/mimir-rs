use super::*;

/// An Ed25519 host key in the form of a file of known hosts, made of
/// 32 bytes of `byte` (no key of anybody's).
fn ed25519(byte: u8) -> String {
    let mut blob = Vec::new();
    blob.extend_from_slice(&11u32.to_be_bytes());
    blob.extend_from_slice(b"ssh-ed25519");
    blob.extend_from_slice(&32u32.to_be_bytes());
    blob.extend_from_slice(&[byte; 32]);
    STANDARD.encode(blob)
}

#[test]
fn a_key_the_users_own_file_has_replaced_is_a_conflict_and_not_taken() {
    // The Go version knew the old key; the user's own file has the new
    // one since the host was rotated. Taking the old one into Mimir's
    // file, which `ssh` reads beside the user's, would let a host with
    // the old key in again (finding M8).
    let old = format!("build.example ssh-ed25519 {}\n", ed25519(1));
    let users = format!("build.example ssh-ed25519 {}\n", ed25519(2));
    let (added, report) = merge_against("", &[&users], &old);
    assert!(added.is_empty(), "{added:?}");
    assert_eq!(
        report.conflicts,
        BTreeSet::from(["build.example".to_owned()])
    );
    // Compared with Mimir's file alone, as before, it would be taken.
    let (added, _) = merge("", &old);
    assert_eq!(added.len(), 1);
}

#[test]
fn a_key_the_users_own_file_knows_already_is_not_written_again() {
    let line = format!("build.example ssh-ed25519 {}\n", ed25519(3));
    let (added, report) = merge_against("", &[&line], &line);
    assert!(added.is_empty());
    assert_eq!(report.known, 1);
    assert!(report.conflicts.is_empty());
}

#[test]
fn a_key_the_users_own_file_revokes_is_a_conflict() {
    let old = format!("build.example ssh-ed25519 {}\n", ed25519(4));
    let users = format!("@revoked * ssh-ed25519 {}\n", ed25519(4));
    let (added, report) = merge_against("", &[&users], &old);
    assert!(added.is_empty());
    assert_eq!(
        report.conflicts,
        BTreeSet::from(["build.example".to_owned()])
    );
}

#[test]
fn a_key_for_another_host_or_port_in_the_users_file_is_no_conflict() {
    let old = format!(
        "build.example ssh-ed25519 {}\n[build.example]:2222 ssh-ed25519 {}\n",
        ed25519(5),
        ed25519(6)
    );
    // Another host, and the same host under another port.
    let users = format!(
        "other.example ssh-ed25519 {}\n[build.example]:2200 ssh-ed25519 {}\n",
        ed25519(7),
        ed25519(8)
    );
    let (added, report) = merge_against("", &[&users], &old);
    assert_eq!(added.len(), 2, "{report:?}");
    assert!(report.conflicts.is_empty());
}

#[test]
fn the_hosts_of_the_old_file_are_named_with_their_ports() {
    let old = format!(
        "a.example,[b.example]:2222 ssh-ed25519 {}\nA.example ssh-ed25519 {}\n",
        ed25519(9),
        ed25519(9)
    );
    assert_eq!(
        hosts_in(&old),
        [("a.example".to_owned(), 22), ("b.example".to_owned(), 2222)]
    );
}

#[test]
fn the_files_ssh_g_names_are_read_and_dev_null_is_none() {
    let dump = "user dev\n\
                    userknownhostsfile ~/.ssh/known_hosts /dev/null\n\
                    globalknownhostsfile /etc/ssh/ssh_known_hosts none\n";
    let home = Path::new("/home/dev");
    assert_eq!(
        files_named(dump, Some(home)),
        Some(vec![
            std::path::PathBuf::from("/home/dev/.ssh/known_hosts"),
            std::path::PathBuf::from("/etc/ssh/ssh_known_hosts"),
        ])
    );
    // Without a home the file below it cannot be named: nothing is
    // compared (it was left out before, and the rest compared).
    assert_eq!(files_named(dump, None), None);
}

#[test]
fn a_file_word_that_cannot_be_named_as_a_file_names_no_files_at_all() {
    // Before finding M3 each of these words was left out and the other
    // files were returned, as if `ssh` read nothing there; the import
    // then compared with too few files and took the old key.
    let home = Path::new("/home/dev");
    for word in [
        "/srv/k/%h",
        "%d/.ssh/known_hosts",
        "${HOME}/.ssh/known_hosts",
        "$HOME/.ssh/known_hosts",
        "~other/.ssh/known_hosts",
        "~",
        "relative/known_hosts",
        "\"/srv/k/with space\"",
    ] {
        let dump = format!(
            "userknownhostsfile ~/.ssh/known_hosts {word}\n\
                 globalknownhostsfile /etc/ssh/ssh_known_hosts\n"
        );
        assert_eq!(files_named(&dump, Some(home)), None, "{word}");
    }
    // A dump that does not name both settings does not say what `ssh`
    // reads.
    assert_eq!(
        files_named("userknownhostsfile ~/.ssh/known_hosts\n", Some(home)),
        None
    );
    assert_eq!(
        files_named(
            "globalknownhostsfile /etc/ssh/ssh_known_hosts\n",
            Some(home)
        ),
        None
    );
    // Settings that name no file at all name no file, and that is known.
    assert_eq!(
        files_named(
            "userknownhostsfile /dev/null\nglobalknownhostsfile none\n",
            Some(home)
        ),
        Some(Vec::new())
    );
}

/// An ECDSA host key on nistp256 made of `byte` (no key of anybody's).
fn ecdsa(byte: u8) -> String {
    let mut point = vec![4u8];
    point.extend_from_slice(&[byte; 64]);
    let mut blob = Vec::new();
    let parts: [&[u8]; 3] = [b"ecdsa-sha2-nistp256", b"nistp256", point.as_slice()];
    for part in parts {
        blob.extend_from_slice(&u32::try_from(part.len()).unwrap().to_be_bytes());
        blob.extend_from_slice(part);
    }
    STANDARD.encode(blob)
}

/// A key blob of a kind Mimir does not take: DSA, or RSA with 1024
/// bits (no key of anybody's).
fn untaken(kind: &str) -> String {
    let parts: Vec<Vec<u8>> = match kind {
        "ssh-dss" => vec![
            b"ssh-dss".to_vec(),
            vec![0x81; 129],
            vec![0x82; 21],
            vec![0x83; 129],
            vec![0x84; 129],
        ],
        _ => vec![b"ssh-rsa".to_vec(), vec![1, 0, 1], vec![0xc5; 128]],
    };
    let mut blob = Vec::new();
    for part in parts {
        blob.extend_from_slice(&u32::try_from(part.len()).unwrap().to_be_bytes());
        blob.extend_from_slice(&part);
    }
    STANDARD.encode(blob)
}

/// A name hashed as `ssh-keygen -H` does, under a salt of `salt`.
fn hashed(name: &str, salt: u8) -> String {
    let salt = [salt; 20];
    format!(
        "|1|{}|{}",
        STANDARD.encode(salt),
        STANDARD.encode(hmac_sha1(&salt, name.as_bytes()))
    )
}

/// Asserts that the old line is a conflict for `build.example` against
/// these users' files and is not taken.
fn conflicts_with(users: &str, old: &str) {
    let (added, report) = merge_against("", &[users], old);
    assert!(added.is_empty(), "{users}\n{added:?}");
    assert_eq!(
        report.conflicts,
        BTreeSet::from(["build.example".to_owned()]),
        "{users}"
    );
}

#[test]
fn a_host_the_users_file_knows_only_with_a_key_of_another_kind_is_a_conflict() {
    // Finding M2: the host was set up anew with an Ed25519 key and the
    // user's file has only that; the Go version still knew its old
    // ECDSA key. Before, only keys of the same kind were compared, so
    // the old ECDSA key was taken and `ssh` trusted it again.
    let old = format!("build.example ecdsa-sha2-nistp256 {}\n", ecdsa(20));
    let users = format!("build.example ssh-ed25519 {}\n", ed25519(21));
    conflicts_with(&users, &old);
    // The same in Mimir's own file.
    let (added, report) = merge(&users, &old);
    assert!(added.is_empty());
    assert_eq!(report.conflicts.len(), 1);
}

#[test]
fn a_host_the_users_file_knows_with_this_key_and_others_is_known() {
    // Keys of other kinds beside this one are no conflict: a host has
    // several. (Passes on the old code too; it guards against the M2
    // fix taking too much away.)
    let users = format!(
        "build.example ssh-ed25519 {}\nbuild.example ecdsa-sha2-nistp256 {}\n",
        ed25519(22),
        ecdsa(23)
    );
    let old = format!("build.example ssh-ed25519 {}\n", ed25519(22));
    let (added, report) = merge_against("", &[&users], &old);
    assert!(added.is_empty());
    assert_eq!(report.known, 1);
    assert!(report.conflicts.is_empty());
    // A host new to every file comes with all its kinds.
    let old = format!(
        "new.example ssh-ed25519 {}\nnew.example ecdsa-sha2-nistp256 {}\n",
        ed25519(24),
        ecdsa(25)
    );
    let (added, report) = merge_against("", &[&users], &old);
    assert_eq!(added.len(), 2, "{report:?}");
}

#[test]
fn a_line_mixing_a_plain_name_with_a_pattern_is_compared_by_its_names() {
    // Finding M3: the whole line was skipped because one word is a
    // pattern, so the user's new key for `build.example` was not seen.
    let old = format!("build.example ssh-ed25519 {}\n", ed25519(26));
    let users = format!("build.example,*.other ssh-ed25519 {}\n", ed25519(27));
    conflicts_with(&users, &old);
}

#[test]
fn a_pattern_line_for_the_host_with_another_key_is_a_conflict() {
    // Finding M3: a pattern line was skipped, so a key the user trusts
    // for `*.example` was never compared.
    let old = format!("build.example ssh-ed25519 {}\n", ed25519(28));
    let users = format!("*.example ssh-ed25519 {}\n", ed25519(29));
    conflicts_with(&users, &old);
    let users = format!("build.exampl? ssh-ed25519 {}\n", ed25519(29));
    conflicts_with(&users, &old);
    // A pattern that is not for this host says nothing of it.
    let users = format!("*.other ssh-ed25519 {}\n", ed25519(29));
    let (added, report) = merge_against("", &[&users], &old);
    assert_eq!(added.len(), 1, "{report:?}");
}

#[test]
fn a_line_that_excludes_the_host_is_a_conflict() {
    // The user's file says this key is not for `build.example`. Before,
    // the line was skipped (`!`) and the key taken for that very host.
    let old = format!("build.example ssh-ed25519 {}\n", ed25519(30));
    let users = format!("*.example,!build.example ssh-ed25519 {}\n", ed25519(30));
    conflicts_with(&users, &old);
    // Excluded from a line with another key: the user keeps the host
    // apart, and Mimir cannot tell why.
    let users = format!("*.example,!build.example ssh-ed25519 {}\n", ed25519(31));
    conflicts_with(&users, &old);
}

#[test]
fn a_line_with_a_key_mimir_does_not_take_still_knows_the_host() {
    // Finding M3: a line of the user's with a DSA or a short RSA key
    // was skipped as unusable, as if the user's file did not know the
    // host at all.
    let old = format!("build.example ssh-ed25519 {}\n", ed25519(32));
    for kind in ["ssh-dss", "ssh-rsa"] {
        let users = format!("build.example {kind} {}\n", untaken(kind));
        conflicts_with(&users, &old);
    }
    // A line longer than the import reads of the old file.
    let users = format!(
        "build.example ssh-ed25519 {} {}\n",
        ed25519(33),
        "c".repeat(MAX_LINE)
    );
    conflicts_with(&users, &old);
    // A certificate authority for the host.
    let users = format!("@cert-authority *.example ssh-ed25519 {}\n", ed25519(34));
    conflicts_with(&users, &old);
}

#[test]
fn a_hashed_line_mimir_cannot_compare_is_a_conflict() {
    // A hashed line of the old file against a hashed line of the
    // user's with another salt: the same host or not, Mimir cannot
    // tell. Before, it was taken.
    let old = format!(
        "{} ssh-ed25519 {}\n",
        hashed("build.example", 35),
        ed25519(36)
    );
    let users = format!(
        "{} ssh-ed25519 {}\n",
        hashed("build.example", 37),
        ed25519(38)
    );
    let (added, report) = merge_against("", &[&users], &old);
    assert!(added.is_empty());
    assert_eq!(report.conflicts_hashed, 1);
    // Against a pattern, likewise.
    let users = format!("*.example ssh-ed25519 {}\n", ed25519(38));
    let (added, report) = merge_against("", &[&users], &old);
    assert!(added.is_empty());
    assert_eq!(report.conflicts_hashed, 1);
    // With this very line there as well, it is known: taking over
    // again stays harmless.
    let users = format!(
        "{} ssh-ed25519 {}\n{}",
        hashed("build.example", 35),
        ed25519(36),
        users
    );
    let (added, report) = merge_against("", &[&users], &old);
    assert!(added.is_empty());
    assert_eq!(report.known, 1, "{report:?}");
}

/// Bytes from hex digits, for the published vectors below.
fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

#[test]
fn hmac_sha1_gives_the_digests_of_rfc_2202() {
    // RFC 2202, section 3, test cases 1, 2, 3, 6 and 7 (the same
    // vectors stand in PyCryptodome, `SelfTest/Hash/test_HMAC.py`).
    // Cases 6 and 7 have a key longer than a block, which is hashed
    // first. Every other test of hashed names here makes its hashes
    // with this same function; these anchor it to the standard.
    let long_key = [0xaa; 80];
    let cases: [(&[u8], &[u8], &str); 5] = [
        (
            &[0x0b; 20],
            b"Hi There",
            "b617318655057264e28bc0b6fb378c8ef146be00",
        ),
        (
            b"Jefe",
            b"what do ya want for nothing?",
            "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79",
        ),
        (
            &[0xaa; 20],
            &[0xdd; 50],
            "125d7342b9ac11cd91a39af48aa17b4f63f175d3",
        ),
        (
            &long_key,
            b"Test Using Larger Than Block-Size Key - Hash Key First",
            "aa4ae5e15272d00e95705637ce8a3b55ed402112",
        ),
        (
            &long_key,
            b"Test Using Larger Than Block-Size Key and Larger Than One Block-Size Data",
            "e8e99d0f45237d786d6bbaa7965c7808bbff1a91",
        ),
    ];
    for (key, data, digest) in cases {
        assert_eq!(hmac_sha1(key, data).to_vec(), hex(digest), "{digest}");
    }
}

/// `example.com` (port 22) hashed as `ssh` writes it with
/// `HashKnownHosts yes`, and the key it stands with: a line from the
/// tests of russh 0.66.2 (`src/keys/known_hosts.rs`,
/// `test_check_known_hosts`, which checks it with HMAC-SHA1 under its
/// default feature `hash-sha1`). Published test data, nobody's host.
const HASHED_EXAMPLE_COM: &str = "|1|O33ESRMWPVkMYIwJ1Uw+n877jTo=|nuuC5vEqXlEZ/8BXQR7m619W6Ak=";
const EXAMPLE_COM_KEY: &str =
    "AAAAC3NzaC1lZDI1NTE5AAAAILIG2T/B0l0gaqj3puu510tu9N1OkQ4znY3LYuEm5zCF"; // gitleaks:allow (test dummy, not a key)

/// `[example.com]:2222` hashed as `ssh-keygen -H` hashes it.
/// Made by the lead with `ssh-keygen -H` (OpenSSH 9.2p1, Debian 12) from
/// a file holding `[example.com]:2222 ssh-ed25519 AAAA…` with the key
/// above, 23 December 2026: the first field of the line it wrote. No
/// published vector for a name with a port was found offline.
const HASHED_EXAMPLE_COM_2222: &str =
    "|1|FDJepJiarO1aRCDvcMYPGEZrXZc=|cHOrKF/AKYZ9Mo0HIwAq7usLlZM=";

#[test]
fn a_name_hashed_by_ssh_is_that_name_in_small_letters_and_nothing_else() {
    let (salt, hash) = hashed_name(HASHED_EXAMPLE_COM).expect("a hashed name OpenSSH reads");
    assert!(hashes_to(&salt, &hash, "example.com"));
    // `ssh` looks up small letters and `[host]:port` for another port.
    for other in [
        "Example.com",
        "example.com.",
        "[example.com]:22",
        "[example.com]:2222",
    ] {
        assert!(!hashes_to(&salt, &hash, other), "{other}");
    }
}

#[test]
fn a_users_file_of_only_hashed_lines_is_compared_by_its_hashes() {
    // `HashKnownHosts yes` (Debian sets it for every user): the user's
    // file has no plain name at all.
    let users = format!("{HASHED_EXAMPLE_COM} ssh-ed25519 {EXAMPLE_COM_KEY}\n");
    // The key the user's file has for the host: known, not written
    // again, no conflict. Capitals in the old file are the same host.
    for name in ["example.com", "Example.COM"] {
        let old = format!("{name} ssh-ed25519 {EXAMPLE_COM_KEY}\n");
        let (added, report) = merge_against("", &[&users], &old);
        assert!(added.is_empty(), "{added:?}");
        assert_eq!(report.known, 1, "{name}: {report:?}");
        assert!(report.conflicts.is_empty(), "{name}: {report:?}");
    }
    // Another key for the host, of the same kind or another: a
    // conflict, not taken.
    for key in [
        format!("ssh-ed25519 {}", ed25519(40)),
        format!("ecdsa-sha2-nistp256 {}", ecdsa(41)),
    ] {
        let old = format!("example.com {key}\n");
        let (added, report) = merge_against("", &[&users], &old);
        assert!(added.is_empty(), "{added:?}");
        assert_eq!(
            report.conflicts,
            BTreeSet::from(["example.com".to_owned()]),
            "{key}"
        );
    }
    // Another host, and the same host on another port: the hashed line
    // says nothing of them.
    let old = format!(
        "other.example ssh-ed25519 {}\n[example.com]:2222 ssh-ed25519 {}\n",
        ed25519(42),
        ed25519(43)
    );
    let (added, report) = merge_against("", &[&users], &old);
    assert_eq!(added.len(), 2, "{report:?}");
    assert!(report.conflicts.is_empty(), "{report:?}");
    // The same hashed line in the old file is known; with a plain line
    // of another key in the user's file it is a conflict named by it.
    let old = format!("{HASHED_EXAMPLE_COM} ssh-ed25519 {EXAMPLE_COM_KEY}\n");
    let (added, report) = merge_against("", &[&users], &old);
    assert!(added.is_empty());
    assert_eq!(report.known, 1, "{report:?}");
    let plain = format!("example.com ssh-ed25519 {}\n", ed25519(44));
    let (added, report) = merge_against("", &[&plain], &old);
    assert!(added.is_empty());
    assert_eq!(report.conflicts, BTreeSet::from(["example.com".to_owned()]));
}

#[test]
fn a_hashed_line_for_a_host_and_port_is_that_name_only() {
    // Made with the function RFC 2202 anchors, over the name as `ssh`
    // looks it up for port 2222.
    let users = format!(
        "{} ssh-ed25519 {}\n",
        hashed("[build.example]:2222", 45),
        ed25519(46)
    );
    let old = format!("[build.example]:2222 ssh-ed25519 {}\n", ed25519(47));
    let (added, report) = merge_against("", &[&users], &old);
    assert!(added.is_empty());
    assert_eq!(
        report.conflicts,
        BTreeSet::from(["[build.example]:2222".to_owned()])
    );
    let old = format!("[build.example]:2222 ssh-ed25519 {}\n", ed25519(46));
    let (_, report) = merge_against("", &[&users], &old);
    assert_eq!(report.known, 1, "{report:?}");
    // Port 22 and another port are other names.
    let old = format!(
        "build.example ssh-ed25519 {}\n[build.example]:2200 ssh-ed25519 {}\n",
        ed25519(47),
        ed25519(48)
    );
    let (added, report) = merge_against("", &[&users], &old);
    assert_eq!(added.len(), 2, "{report:?}");
}

#[test]
fn a_name_with_a_port_hashed_by_ssh_keygen_is_that_name_and_port() {
    let (salt, hash) =
        hashed_name(HASHED_EXAMPLE_COM_2222).expect("a hashed name as ssh-keygen writes it");
    assert!(hashes_to(&salt, &hash, "[example.com]:2222"));
    for other in ["example.com", "example.com:2222", "[example.com]:22"] {
        assert!(!hashes_to(&salt, &hash, other), "{other}");
    }
    let users = format!("{HASHED_EXAMPLE_COM_2222} ssh-ed25519 {EXAMPLE_COM_KEY}\n");
    let old = format!("[example.com]:2222 ssh-ed25519 {}\n", ed25519(49));
    let (added, report) = merge_against("", &[&users], &old);
    assert!(added.is_empty());
    assert_eq!(
        report.conflicts,
        BTreeSet::from(["[example.com]:2222".to_owned()])
    );
}

#[test]
fn a_hashed_name_mimir_cannot_read_in_the_users_file_is_a_conflict() {
    // Before, such a line named no host (as `ssh`, which skips it as a
    // bad host hash), and the old key was taken beside it, although
    // Mimir could not tell for which host the user had written it.
    let old = format!("build.example ssh-ed25519 {}\n", ed25519(50));
    let salt = STANDARD.encode([51u8; 20]);
    let hash = STANDARD.encode([52u8; 20]);
    let short = STANDARD.encode([53u8; 19]);
    let unpadded = salt.trim_end_matches('=').to_owned();
    let unreadable = [
        format!("|1|{short}|{hash}"),
        format!("|1|{salt}|{short}"),
        format!("|1|not*base64|{hash}"),
        format!("|1|{unpadded}|{hash}"),
        format!("|2|{salt}|{hash}"),
        format!("|1|{salt}"),
    ];
    for names in &unreadable {
        let users = format!("{names} ssh-ed25519 {}\n", ed25519(54));
        conflicts_with(&users, &old);
    }
    // A hashed line of the old file against it, likewise.
    let old_hashed = format!(
        "{} ssh-ed25519 {}\n",
        hashed("build.example", 55),
        ed25519(50)
    );
    let users = format!("{} ssh-ed25519 {}\n", unreadable[0], ed25519(54));
    let (added, report) = merge_against("", &[&users], &old_hashed);
    assert!(added.is_empty());
    assert_eq!(report.conflicts_hashed, 1, "{report:?}");
    // With this very key for the host in the files, the line is known:
    // a broken line hides no key that is there.
    let users = format!(
        "{} ssh-ed25519 {}\nbuild.example ssh-ed25519 {}\n",
        unreadable[0],
        ed25519(54),
        ed25519(50)
    );
    let (added, report) = merge_against("", &[&users], &old);
    assert!(added.is_empty());
    assert_eq!(report.known, 1, "{report:?}");
    assert!(report.conflicts.is_empty(), "{report:?}");
}

#[test]
fn patterns_match_as_openssh_matches_them() {
    let matches =
        |pattern: &str, text: &str| pattern_matches(pattern.as_bytes(), text.as_bytes());
    assert!(matches("*", "build.example"));
    assert!(matches("*.example", "build.example"));
    assert!(matches("b?ild.*", "build.example"));
    assert!(matches("[build.example]:*", "[build.example]:2222"));
    assert!(matches("build.example", "build.example"));
    assert!(!matches("build.example", "build.example.org"));
    assert!(!matches("*.example", "build.example.org"));
    assert!(!matches("?", ""));
    assert!(matches("**", ""));
    // Many wildcards do not take long.
    let pattern = "*a".repeat(2000);
    assert!(!matches(&pattern, &"b".repeat(253)));
}

#[test]
fn an_import_compares_with_the_users_files_and_writes_only_mimirs() {
    let base = tempfile::tempdir().unwrap();
    let old = base.path().join("go_known_hosts");
    let own = base.path().join("mimir").join("known_hosts");
    let users = base.path().join("users_known_hosts");
    std::fs::write(
        &old,
        format!(
            "build.example ssh-ed25519 {}\nnew.example ssh-ed25519 {}\n",
            ed25519(10),
            ed25519(11)
        ),
    )
    .unwrap();
    let users_text = format!("build.example ssh-ed25519 {}\n", ed25519(12));
    std::fs::write(&users, &users_text).unwrap();
    let mut asked = Vec::new();
    let report = import_file_checked(&old, &own, |hosts| {
        asked = hosts.to_vec();
        Some(vec![users.clone(), base.path().join("not-there")])
    })
    .expect("imported");
    assert_eq!(
        asked,
        [
            ("build.example".to_owned(), 22),
            ("new.example".to_owned(), 22)
        ]
    );
    assert_eq!(
        report.conflicts,
        BTreeSet::from(["build.example".to_owned()])
    );
    assert_eq!(report.taken, BTreeSet::from(["new.example".to_owned()]));
    let written = std::fs::read_to_string(&own).unwrap();
    assert!(written.contains("new.example"), "{written}");
    assert!(!written.contains("build.example"), "{written}");
    // The user's file is only read.
    assert_eq!(std::fs::read_to_string(&users).unwrap(), users_text);
}

#[test]
fn without_the_users_files_nothing_is_taken_over() {
    let base = tempfile::tempdir().unwrap();
    let old = base.path().join("go_known_hosts");
    let own = base.path().join("known_hosts");
    std::fs::write(&old, format!("a.example ssh-ed25519 {}\n", ed25519(13))).unwrap();
    // `ssh -G` could not be asked.
    assert_eq!(
        import_file_checked(&old, &own, |_| None),
        Err(ImportError::UsersFiles)
    );
    // A file that is there and cannot be read whole: a directory.
    let unreadable = base.path().join("a-directory");
    std::fs::create_dir(&unreadable).unwrap();
    assert_eq!(
        import_file_checked(&old, &own, |_| Some(vec![unreadable.clone()])),
        Err(ImportError::UsersFiles)
    );
    assert!(!own.exists());
}
