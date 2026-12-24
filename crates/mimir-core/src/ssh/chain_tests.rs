//! The way through the jump hosts, as words and as the line a shell is
//! given: nothing here starts an `ssh`. The whole way against servers of the
//! test is in `tests/ssh_chain.rs`.

use mimir_proto::ssh::SshLogin;

use super::*;
use crate::ssh::tests::dump_with;

#[test]
fn a_hop_whose_host_key_is_not_really_checked_gets_nothing_and_the_pane_says_why() {
    let second = || {
        Some(HopAt {
            number: 2,
            host: "two.invalid".to_owned(),
        })
    };
    let mut found = LoginHops::default();
    let checked = read_configured(dump_with(&[]).as_bytes());
    assert!(found.checked(checked, None).is_some());
    assert_eq!(found.withheld, None);
    let weak = read_configured(dump_with(&["stricthostkeychecking accept-new"]).as_bytes());
    assert!(found.checked(weak, second()).is_none());
    assert_eq!(
        found.withheld,
        Some(ConnectFailure::SecretWithheld {
            hop: second(),
            weakness: HostKeyWeakness::AcceptNew,
        })
    );
    // `ssh -G` that did not answer: nothing, and said as such; the
    // first reason stays.
    assert!(found.checked(None, None).is_none());
    assert!(matches!(
        found.withheld,
        Some(ConnectFailure::SecretWithheld { hop: Some(_), .. })
    ));
    let mut unread = LoginHops::default();
    assert!(unread.checked(None, None).is_none());
    assert_eq!(
        unread.withheld,
        Some(ConnectFailure::SecretWithheld {
            hop: None,
            weakness: HostKeyWeakness::SettingsUnread,
        })
    );
}

#[test]
fn the_words_for_the_jump_host_are_those_of_its_proxy_command() {
    let host = behind_a_jump_host(SshJump {
        host: "jump.invalid".to_owned(),
        port: 2222,
        user: "gate".to_owned(),
        auth: SshAuth::Password,
        key_path: String::new(),
        ..SshJump::default()
    });
    let words = host
        .hop_words(0, &HopLogin::default(), true)
        .expect("words");
    let line = host.chain.line().expect("a line");
    assert_eq!(words.first().map(String::as_str), Some("ssh"));
    for word in &words {
        assert!(line.contains(&proxy_word(word).unwrap()), "{word}");
    }
    assert!(!words.iter().any(|word| word == "-W"));
    assert!(words.ends_with(&["-l".to_owned(), "gate".to_owned()]));
}

/// A host behind this one jump host.
pub(in crate::ssh) fn behind_a_jump_host(jump: SshJump) -> SshHost {
    behind(vec![jump]).expect("a good profile")
}

/// A host behind these jump hosts, in the order of the way.
fn behind(jumps: Vec<SshJump>) -> Result<SshHost, HostError> {
    let profile = SshProfile {
        id: "0123456789abcdef0123456789abcdef".to_owned(),
        host: "target.invalid".to_owned(),
        user: "dev".to_owned(),
        jumps,
        ..SshProfile::default()
    };
    let client = SshClient {
        program: "ssh".into(),
        config: Some("/dev/null".into()),
        known_hosts: Some("/k/known_hosts".into()),
        own_known_hosts: None,
        agent: false,
        control_directory: "/nonexistent/control".into(),
    };
    SshHost::new(profile, client)
}

#[test]
fn the_way_through_a_jump_host_is_one_program_with_every_word_quoted() {
    let host = behind_a_jump_host(SshJump {
        // An address with a zone: its `%` is not a token of `ssh`.
        host: "fe80::1%eth0".to_owned(),
        port: 2222,
        user: String::new(),
        auth: SshAuth::Key,
        key_path: "~/keys/my key".to_owned(),
        ..SshJump::default()
    });
    assert_eq!(
        host.chain.line(),
        Some(
            "'ssh' '-F' '/dev/null' '-o' 'ControlMaster=no' '-o' 'ControlPath=none' \
             '-o' 'ConnectTimeout=10' '-o' 'ServerAliveInterval=15' \
             '-o' 'ServerAliveCountMax=2' '-o' 'UserKnownHostsFile=/k/known_hosts' \
             '-o' 'GlobalKnownHostsFile=/dev/null' '-o' 'IdentityAgent=none' \
             '-o' 'ForwardAgent=no' \
             '-o' 'IdentitiesOnly=yes' '-i' '~/keys/my key' '-p' '2222' '-l' 'dev' \
             '-W' '[%h]:%p' '--' 'fe80::1%%eth0' 2>/dev/tty"
        )
    );
    // The way is known only to a call that may make the connection.
    let making = host.making();
    assert!(making
        .iter()
        .any(|word| word.to_string_lossy().starts_with("ProxyCommand='ssh' ")));
    assert!(!host
        .options_on(NO_CONNECTION)
        .iter()
        .any(|word| word.to_string_lossy().contains("ProxyCommand")));
}

/// The values of every `-o name=…` of these words, in order.
fn option_values(words: &[String], name: &str) -> Vec<String> {
    let prefix = format!("{name}=");
    words
        .windows(2)
        .filter(|pair| pair[0] == "-o")
        .filter_map(|pair| pair[1].strip_prefix(&prefix).map(str::to_owned))
        .collect()
}

#[test]
fn the_ssh_to_a_jump_host_names_its_agent_and_never_inherits_the_logins() {
    // Mimir's agent of a login lives below the runtime directory; `ssh`
    // puts the value of its own `IdentityAgent` into `SSH_AUTH_SOCK`
    // for its `ProxyCommand`, so a jump `ssh` that names none would ask
    // Mimir's agent (finding V4).
    let mimirs = "/run/user/1000/mimir-rs/ssh-keys/0123456789abcdef/agent.sock";
    let users = Path::new("/run/user/1000/keyring/ssh");
    let jump = SshJump {
        host: "bastion.invalid".to_owned(),
        port: 22,
        user: String::new(),
        auth: SshAuth::Agent,
        key_path: String::new(),
        ..SshJump::default()
    };
    for login in [
        SshLogin::Configured,
        SshLogin::VaultKey {
            key: "k".to_owned(),
            ignore_forward_agent: false,
        },
        SshLogin::HardwareKey {
            key: "k".to_owned(),
        },
    ] {
        let profile = SshProfile {
            id: "0123456789abcdef0123456789abcdef".to_owned(),
            host: "target.invalid".to_owned(),
            user: "dev".to_owned(),
            jumps: vec![jump.clone()],
            login,
            ..SshProfile::default()
        };
        for agent in [true, false] {
            let client = SshClient {
                program: "ssh".into(),
                config: Some("/dev/null".into()),
                known_hosts: Some("/k/known_hosts".into()),
                own_known_hosts: None,
                agent,
                control_directory: "/nonexistent/control".into(),
            };
            for given in [
                Some(users),
                None,
                // A path `ssh` would read as something else is not given.
                Some(Path::new("/tmp/my agent/sock")),
                Some(Path::new("/tmp/$HOME/sock")),
            ] {
                let words = jump_words_with(
                    &profile,
                    &jump,
                    &client,
                    given,
                    &HopLogin::default(),
                    true,
                    None,
                )
                .unwrap();
                let agents = option_values(&words, "IdentityAgent");
                let expected = if agent && given == Some(users) {
                    users.to_str().unwrap()
                } else {
                    "none"
                };
                assert_eq!(agents, [expected], "{words:?}");
                assert_eq!(option_values(&words, "ForwardAgent"), ["no"], "{words:?}");
                assert!(
                    !words
                        .iter()
                        .any(|word| word.contains("mimir-rs/ssh-keys") || word.contains(mimirs)),
                    "{words:?}"
                );
            }
        }
    }
    // The line `ssh` runs is made of the same words.
    let profile = SshProfile {
        id: "0123456789abcdef0123456789abcdef".to_owned(),
        host: "target.invalid".to_owned(),
        user: "dev".to_owned(),
        jumps: vec![jump],
        ..SshProfile::default()
    };
    let host = SshHost::new(profile, SshClient::for_user("/nonexistent/control".into()))
        .expect("a good profile");
    let line = host.chain.line().unwrap();
    assert!(line.contains("'-o' 'IdentityAgent="), "{line}");
    assert!(line.contains("'-o' 'ForwardAgent=no'"), "{line}");
}

#[test]
fn a_jump_host_that_asks_for_a_password_is_told_to_use_no_key() {
    let host = behind_a_jump_host(SshJump {
        host: "bastion.invalid".to_owned(),
        port: 22,
        user: "ops".to_owned(),
        auth: SshAuth::Password,
        key_path: String::new(),
        ..SshJump::default()
    });
    let jump = host.chain.line().unwrap();
    assert!(
        jump.contains("'-o' 'PreferredAuthentications=password,keyboard-interactive'"),
        "{jump}"
    );
    assert!(jump.contains("'-o' 'PubkeyAuthentication=no'"), "{jump}");
    assert!(jump.ends_with("'-p' '22' '-l' 'ops' '-W' '[%h]:%p' '--' 'bastion.invalid' 2>/dev/tty"));
    assert!(!jump.contains("'-i'"), "{jump}");
}

#[test]
fn another_jump_host_is_another_connection() {
    let jump = |host: &str| SshJump {
        host: host.to_owned(),
        port: 22,
        user: String::new(),
        auth: SshAuth::Agent,
        key_path: String::new(),
        ..SshJump::default()
    };
    let one = behind_a_jump_host(jump("one.invalid"));
    let other = behind_a_jump_host(jump("other.invalid"));
    let again = behind_a_jump_host(jump("one.invalid"));
    assert_ne!(one.connections, other.connections);
    assert_eq!(one.connections, again.connections);
}

fn hop(number: u8) -> SshJump {
    SshJump {
        host: format!("hop{number}.invalid"),
        port: 2200 + u16::from(number),
        user: format!("user{number}"),
        slot: number,
        ..SshJump::default()
    }
}

/// What `ssh` and then a shell make of a `ProxyCommand` on the way to this
/// host and port: the tokens filled in, the line taken apart by `/bin/sh`.
fn started_as(line: &str, host: &str, port: u16) -> Vec<String> {
    let mut filled = String::new();
    let mut characters = line.chars();
    while let Some(character) = characters.next() {
        if character != '%' {
            filled.push(character);
            continue;
        }
        match characters.next() {
            Some('%') => filled.push('%'),
            Some('h') => filled.push_str(host),
            Some('p') => filled.push_str(&port.to_string()),
            other => panic!("ssh does not know the token {other:?}"),
        }
    }
    // Where what it says goes is no word of it, and a test has no terminal.
    let filled = filled
        .strip_suffix(SAYS_IN_THE_PANE)
        .expect("what a hop says is heard in the pane");
    let told = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("printf '%s\\n' {filled}"))
        .output()
        .unwrap();
    assert!(told.status.success(), "{filled}");
    String::from_utf8(told.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// The way through three jump hosts, taken apart level by level as `ssh` and
/// the shell do. Fails if a level were not quoted or its `%` not doubled
/// (`nested_word`), if the hops stood in another order (`way_lines`), or if
/// the `ssh` to one of them lacked an option of its own: its known hosts, its
/// agent named, no forwarding (`jump_words_with`).
#[test]
fn a_chain_of_three_starts_one_ssh_for_each_hop_each_with_options_of_its_own() {
    let host = behind(vec![hop(1), hop(2), hop(3)]).unwrap();
    let handed = "/bin/sh -c '[ \"$1\" = HOSTNAME ] && \"$0\"; exit 0' /opt/mimir %I %H";
    let plain = vec![HopLogin::default(); 3];
    let with_command = vec![HopLogin::new(None, Some(handed)); 3];
    assert_eq!(host.line_for(&plain).unwrap().as_deref(), host.chain.line());

    for (logins, command) in [(plain, None), (with_command, Some(handed))] {
        let mut way = host.line_for(&logins).unwrap();
        // From the target back to this machine.
        let mut reached = ("target.invalid".to_owned(), 22);
        for number in [3_u8, 2, 1] {
            let line = way.take().expect("a way to every hop");
            let words = started_as(&line, &reached.0, reached.1);
            assert_eq!(words[0], "ssh");
            let expected = [
                "-W".to_owned(),
                format!("[{}]:{}", reached.0, reached.1),
                "--".to_owned(),
                format!("hop{number}.invalid"),
            ];
            assert!(words.ends_with(&expected), "{words:?}");
            let port = (2200 + u16::from(number)).to_string();
            assert!(words.windows(2).any(|pair| pair == ["-p", &port]));
            let user = format!("user{number}");
            assert!(words.windows(2).any(|pair| pair == ["-l", &user]));
            for (name, value) in [
                ("ForwardAgent", "no"),
                ("IdentityAgent", "none"),
                ("ControlMaster", "no"),
                ("ControlPath", "none"),
                ("UserKnownHostsFile", "/k/known_hosts"),
            ] {
                assert_eq!(option_values(&words, name), [value], "{words:?}");
            }
            let commands = option_values(&words, "KnownHostsCommand");
            assert_eq!(commands.first().map(String::as_str), command);
            way = option_values(&words, "ProxyCommand").pop();
            reached = (format!("hop{number}.invalid"), 2200 + u16::from(number));
        }
        assert_eq!(way, None, "this machine connects to the first hop itself");
    }
}

/// Fails if a chain that is too long, or that comes by one place twice, were
/// not refused before anything starts (`Chain::new`).
#[test]
fn a_chain_that_is_too_long_or_comes_by_a_place_twice_is_refused() {
    let refused = |jumps| matches!(behind(jumps), Err(HostError::Invalid(_)));
    assert!(behind(Vec::new()).unwrap().chain.line().is_none());
    assert!(!refused((1..=5).map(hop).collect()));
    assert!(refused((1..=6).map(hop).collect()));
    assert!(refused(vec![hop(1), hop(2), hop(1)]));
    // The host in other letters is the same place; another user or port is
    // another one.
    let shouted = SshJump {
        host: "HOP1.invalid".to_owned(),
        ..hop(1)
    };
    assert!(refused(vec![hop(1), shouted]));
    let other_user = SshJump {
        user: "other".to_owned(),
        ..hop(1)
    };
    assert!(!refused(vec![hop(1), other_user]));
    let other_port = SshJump { port: 9, ..hop(1) };
    assert!(!refused(vec![hop(1), other_port]));
}

/// Another order is another way, so it does not find the connection that
/// stands for the first one. Fails if the name of the socket were not made
/// from the whole way (`SshHost::new`).
#[test]
fn another_order_of_the_hops_is_another_connection() {
    let one = behind(vec![hop(1), hop(2)]).unwrap();
    let other = behind(vec![hop(2), hop(1)]).unwrap();
    let again = behind(vec![hop(1), hop(2)]).unwrap();
    assert_ne!(one.connections, other.connections);
    assert_eq!(one.connections, again.connections);
}

/// Fails if one host that forwards an agent, or one that could not be asked,
/// did not count for the whole way (`SshHost::way_forwards_agent`).
#[test]
fn an_agent_forwarded_anywhere_on_the_way_counts_and_so_does_not_knowing() {
    let no = || Some("forwardagent no\n".to_owned());
    let yes = || Some("forwardagent yes\n".to_owned());
    let told = |target: Option<String>, hops: &[Option<String>]| {
        SshHost::way_forwards_agent(target.as_deref(), hops)
    };
    assert_eq!(told(no(), &[]), Some(false));
    assert_eq!(told(no(), &[no(), no()]), Some(false));
    assert_eq!(told(no(), &[no(), yes()]), Some(true));
    assert_eq!(told(yes(), &[no()]), Some(true));
    assert_eq!(told(no(), &[no(), None]), None);
    assert_eq!(told(None, &[no()]), None);
}

/// Asks the real `ssh -G`, which reads the configuration of the test and
/// connects to nothing. Fails if a hop whose host key is not really checked
/// were given its secret, if that kept the secret of another hop back, or if
/// a hop were named or counted wrongly (`SshHost::login_hops`).
#[tokio::test]
async fn a_hop_whose_host_key_is_not_checked_is_named_and_gets_no_secret() {
    let place = tempfile::tempdir().unwrap();
    let config = place.path().join("ssh_config");
    std::fs::write(
        &config,
        "Host hop2.invalid\n  StrictHostKeyChecking accept-new\n",
    )
    .unwrap();
    let with_password = |number| SshJump {
        auth: SshAuth::Password,
        ..hop(number)
    };
    let profile = SshProfile {
        id: "0123456789abcdef0123456789abcdef".to_owned(),
        host: "target.invalid".to_owned(),
        user: "dev".to_owned(),
        auth: SshAuth::Password,
        jumps: vec![with_password(1), with_password(2), with_password(3)],
        ..SshProfile::default()
    };
    let client = SshClient {
        program: "ssh".into(),
        config: Some(config),
        known_hosts: Some("/k/known_hosts".into()),
        own_known_hosts: None,
        agent: false,
        control_directory: "/nonexistent/control".into(),
    };
    let host = SshHost::new(profile, client).unwrap();
    let at = host.place_by_count().expect("a place");
    let kept = [
        SecretSlot::Login,
        SecretSlot::Jump,
        SecretSlot::Hop(2),
        SecretSlot::Hop(3),
    ];
    let found = host.login_hops(&at, &kept, None).await;
    let given: Vec<(SecretSlot, &str, usize)> = found
        .hops
        .iter()
        .map(|hop| (hop.slot, hop.user.as_str(), hop.away))
        .collect();
    assert_eq!(
        given,
        [
            (SecretSlot::Login, "dev", 0),
            (SecretSlot::Jump, "user1", 3),
            (SecretSlot::Hop(3), "user3", 1),
        ]
    );
    assert_eq!(
        found.withheld,
        Some(ConnectFailure::SecretWithheld {
            hop: Some(HopAt {
                number: 2,
                host: "hop2.invalid".to_owned(),
            }),
            weakness: HostKeyWeakness::AcceptNew,
        })
    );
    // A hop nothing is kept for is no part of it.
    let found = host.login_hops(&at, &[SecretSlot::Login], None).await;
    assert_eq!((found.hops.len(), found.withheld), (1, None));
}

/// Review of the patch for chains, S3: `ssh` hands a `ProxyCommand` to
/// `$SHELL`, the user's own, and the lines of a way are written for
/// `/bin/sh` alone.
///
/// Fails where a login through jump hosts is not given `SHELL=/bin/sh`
/// (`Chain::environment`), or where one without any is given it.
#[test]
fn a_login_through_jump_hosts_names_the_shell_its_lines_are_written_for() {
    let direct = behind(vec![]).unwrap();
    assert_eq!(direct.chain.environment(), None);
    for hops in [vec![hop(1)], vec![hop(1), hop(2), hop(3)]] {
        let through = behind(hops).unwrap();
        assert_eq!(
            through.chain.environment(),
            Some(("SHELL", OsString::from("/bin/sh")))
        );
    }
    // The shell the tests here take the lines apart with.
    assert_eq!(WAY_SHELL, "/bin/sh");
}

/// The longest way a profile may have is far below the longest line: the
/// quotes of a line grow with every level, three for each quote of the level
/// before. Missing in the review of the patch.
///
/// Fails where the nesting grows faster than `MAX_WAY` allows for five hops
/// with the longest values a profile may name, or where five hops are
/// refused for their length.
#[test]
fn a_way_of_five_hops_with_long_names_stays_below_the_longest_line() {
    let long = |number: u8| SshJump {
        // The longest host and user a profile may name, and a long key.
        host: format!("{}.hop{number}.invalid", "a".repeat(240)),
        user: "u".repeat(128),
        auth: SshAuth::Key,
        key_path: format!("/keys/{}", "k".repeat(1000)),
        ..hop(number)
    };
    let host = behind((1..=5).map(long).collect()).expect("five hops");
    let line = host.chain.line().expect("a line");
    assert!(line.len() < MAX_WAY, "{} bytes", line.len());
    // One argument of a process, with the name of the option before it.
    assert!(line.len() + "ProxyCommand=".len() < 128 << 10);
    // With what a login adds for each hop: a configuration of its own and
    // the command that hands over the host key.
    let login = HopLogin {
        config: Some(PathBuf::from(format!(
            "/run/user/1000/mimir-rs/{}",
            "c".repeat(200)
        ))),
        known_hosts_command: Some(
            "/bin/sh -c '[ \"$1\" = HOSTNAME ] && \"$0\" --host-key-from-ssh \"$2\" \"$3\" \"$4\" \
             </dev/null >/dev/null 2>&1; exit 0' /opt/mimir/bin/mimir %I %H %t %K"
                .to_owned(),
        ),
    };
    let with_logins = host
        .line_for(&vec![login; 5])
        .expect("a line")
        .expect("through hops");
    assert!(with_logins.len() < MAX_WAY, "{} bytes", with_logins.len());
    // A sixth hop is refused as one too many, not as too long.
    assert!(behind((1..=6).map(long).collect()).is_err());
}
