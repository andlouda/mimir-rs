//! Every fixed word has a form the log takes, with what stands beside it. One
//! it does not take is never written: two words of the vault were too long
//! until 28 December 2026, and what waited behind them in the core's own log
//! was not written either (`crate::security_log`).

use super::*;

/// Fails if a word of a list is longer than a line may say, or has a character
/// no word has.
#[test]
fn the_log_takes_every_word_there_is() {
    let lists: [&[&str]; 28] = [
        &HELD_EVENTS,
        &[USER, HOOK, LOGIN, CORE, UNKNOWN],
        &[
            HELLO,
            NO_HELLO,
            CORE_LINES_LOST,
            RECORD_NEVER_KEPT,
            WAY_CONFIRMED,
            HOOK_CHECK,
        ],
        &Tool::NAMES,
        &ROLES,
        &USER_ACTIONS,
        &AI_CLIENT_ACTIONS,
        &PANE_ACTIONS,
        &SET_ACTIONS,
        &PRESET_ACTIONS,
        &BAR_ACTIONS,
        &HOOK_EVENTS,
        &HOOK_ACTIONS,
        &HOST_HOOK_ACTIONS,
        &HOST_HOOK_EVENTS,
        &HOST_SEEN_EVENTS,
        &HOST_KEY_ACTIONS,
        &CHECK_ACTIONS,
        &HOOK_PROGRAM_EVENTS,
        &RECORD_ACTIONS,
        &VAULT_ACTIONS,
        &PEER_ACTIONS,
        &SEAL_ACTIONS,
        &KEYRING_ACTIONS,
        &LOGIN_EVENTS,
        &KEY_EVENTS,
        &ACCEPTED_EVENTS,
        &CLIENT_EVENTS,
    ];
    let refused: Vec<_> = lists
        .iter()
        .flat_map(|list| list.iter())
        .filter(|word| !is_word(word))
        .collect();
    assert!(refused.is_empty(), "{refused:?}");
}

/// The id of a profile, or of a key.
const ID: &str = "0123456789abcdef0123456789abcdef";
/// The fingerprint of a public key that is none.
const FINGERPRINT: &str = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

/// An entry with nothing beside its word.
fn plain(role: &'static str, client: &str, tool: &'static str) -> AuditEntry {
    AuditEntry {
        role,
        client: client.to_owned(),
        ..crate::vault_lock::vault_entry(tool)
    }
}

/// The words that are written by [`AuditSink::record`], each in an entry with
/// what has to stand beside it, and with nothing else.
fn entries() -> Vec<AuditEntry> {
    let window = crate::access::WINDOW;
    let of_host = |entry: AuditEntry| AuditEntry {
        profile: Some(ID.to_owned()),
        ..entry
    };
    let of_pane = |entry: AuditEntry| AuditEntry {
        pane: Some(3),
        ..entry
    };
    let mut entries = Vec::new();
    let alone: [&[&'static str]; 13] = [
        &USER_ACTIONS,
        &AI_CLIENT_ACTIONS,
        &SET_ACTIONS,
        &PRESET_ACTIONS,
        &BAR_ACTIONS,
        &HOOK_ACTIONS,
        &HOST_HOOK_ACTIONS,
        &CHECK_ACTIONS,
        &HOOK_PROGRAM_EVENTS,
        &RECORD_ACTIONS,
        &VAULT_ACTIONS,
        &PEER_ACTIONS,
        &SEAL_ACTIONS,
    ];
    for word in alone.into_iter().flatten().copied() {
        entries.push(plain(USER, window, word));
    }
    for word in PANE_ACTIONS {
        entries.push(of_pane(plain(USER, window, word)));
    }
    for word in HOST_HOOK_EVENTS.into_iter().chain(HOST_KEY_ACTIONS) {
        entries.push(of_host(plain(USER, window, word)));
    }
    for word in HOOK_EVENTS.into_iter().chain(HELD_EVENTS) {
        entries.push(plain(HOOK, HOOK_CLIENT, word));
        entries.push(of_host(plain(HOOK, HOOK_CLIENT, word)));
    }
    for word in HOST_SEEN_EVENTS {
        entries.push(of_host(plain(CORE, CORE_CLIENT, word)));
    }
    for word in LOGIN_EVENTS {
        entries.push(of_pane(of_host(plain(LOGIN, LOGIN_CLIENT, word))));
    }
    for word in KEY_EVENTS {
        let entry = AuditEntry {
            ssh_key: Some(ID.to_owned()),
            ..plain(LOGIN, LOGIN_CLIENT, word)
        };
        let used = word == "login_key_used";
        entries.push(if used { of_host(entry) } else { entry });
    }
    for word in ACCEPTED_EVENTS {
        let taken = word == "login_key_accepted";
        entries.push(of_pane(of_host(AuditEntry {
            ssh_key: taken.then(|| FINGERPRINT.to_owned()),
            ..plain(LOGIN, LOGIN_CLIENT, word)
        })));
    }
    for role in ROLES {
        for word in Tool::NAMES.into_iter().chain(CLIENT_EVENTS).chain([HELLO]) {
            entries.push(plain(role, "a client", word));
        }
    }
    for word in [HELLO, NO_HELLO] {
        entries.push(AuditEntry {
            outcome: AuditOutcome::Refused(RefusalCode::Protocol),
            ..plain(UNKNOWN, "a client", word)
        });
    }
    // The codes of a refusal, and the other outcomes. A code that comes to
    // the protocol does not get past this `match` without a place above.
    let codes = [
        RefusalCode::Disabled,
        RefusalCode::Level,
        RefusalCode::Isolated,
        RefusalCode::UnknownPane,
        RefusalCode::NotConfirmed,
        RefusalCode::Invalid,
        RefusalCode::Busy,
        RefusalCode::RateLimited,
        RefusalCode::Protocol,
        RefusalCode::Barred,
        RefusalCode::Locked,
        RefusalCode::Key,
        RefusalCode::Asked,
    ];
    for code in codes {
        match code {
            RefusalCode::Disabled
            | RefusalCode::Level
            | RefusalCode::Isolated
            | RefusalCode::UnknownPane
            | RefusalCode::NotConfirmed
            | RefusalCode::Invalid
            | RefusalCode::Busy
            | RefusalCode::RateLimited
            | RefusalCode::Protocol
            | RefusalCode::Barred
            | RefusalCode::Locked
            | RefusalCode::Key
            | RefusalCode::Asked => {}
        }
    }
    let outcomes = codes.map(AuditOutcome::Refused).into_iter().chain([
        AuditOutcome::Allowed,
        AuditOutcome::Done,
        AuditOutcome::ClientLeft,
        AuditOutcome::Unknown,
    ]);
    for outcome in outcomes {
        entries.push(AuditEntry {
            outcome,
            ..plain(ROLES[0], "a client", HELLO)
        });
    }
    entries
}

/// Every rule for the form of a line, not only the one for its word: the role,
/// the client, and what has to stand beside a word. Finding M1 of the review of
/// `9e941716`. Fails if a word is missing from the list its role goes by, or if
/// the half of the log that reads does not take what the other one writes.
#[test]
fn every_word_is_written_and_read_under_its_role() {
    let refused: Vec<_> = entries()
        .into_iter()
        .filter(|entry| {
            let line = encode(entry);
            // The words of a change that may fail have a way of their own
            // (`change`), and that one takes them.
            let of_a_change = UsersChange::of_word(entry.tool).is_some();
            AuditLog::takes(entry) == of_a_change
                || !line
                    .and_then(|line| decode(line.trim_end().as_bytes()))
                    .is_some_and(|read| read.tool == entry.tool && read.role == entry.role)
        })
        .map(|entry| (entry.role, entry.tool, entry.outcome))
        .collect();
    assert!(refused.is_empty(), "{refused:?}");
}

/// The same for the lines that have a writer of their own.
#[test]
fn every_line_with_a_writer_of_its_own_is_written_and_read() {
    let reads = |line: Option<String>, what: &str| {
        let line = line.unwrap_or_else(|| panic!("not written: {what}"));
        assert!(decode(line.trim_end().as_bytes()).is_some(), "{line}");
    };
    let window = crate::access::WINDOW;
    for word in KEYRING_ACTIONS {
        let entry = plain(USER, window, word);
        reads(encode_with(&entry, Some("/usr/bin/keyring")), word);
    }
    for word in PEER_ACTIONS {
        reads(encode_peers(1, word, 2), word);
    }
    reads(encode_core_lines_lost(1, 1), CORE_LINES_LOST);
    for count in [Some(7), None] {
        reads(Some(encode_never_kept(1, count)), RECORD_NEVER_KEPT);
    }
    reads(encode_dropped(1, Some(3), 2), "record_dropped");
    for tool in HOOK_EVENTS
        .into_iter()
        .filter(|word| *word != crate::record::DROPPED_WORD)
        .chain([HOOK_CHECK])
    {
        let key = RefusedKey {
            profile: ID.to_owned(),
            tool,
            code: RefusalCode::Invalid,
        };
        reads(encode_refused_more(1, &key, 2), tool);
    }
    for checked in crate::guard::TOOLS.into_iter().chain(["unknown"]) {
        for rule in crate::guard::RULES.into_iter().chain(["none"]) {
            for verdict in ["deny", "ask", "none"] {
                let record = CheckRecord {
                    time: 1,
                    pane: Some(3),
                    profile: None,
                    checked,
                    verdict,
                    rule,
                };
                reads(encode_check(&record), rule);
            }
        }
    }
}

/// The words of the vault, written and read back as they are logged. Fails if
/// one of them is taken by one half of the log alone.
#[test]
fn every_word_of_the_vault_is_written_and_read() {
    let place = tempfile::tempdir().unwrap();
    let log = AuditLog::open(place.path()).unwrap();
    for word in VAULT_ACTIONS {
        match UsersChange::of_word(word) {
            Some(change) => change::Intent::new(change)
                .begin(&log)
                .expect(word)
                .succeeded(),
            None => log
                .record(&crate::vault_lock::vault_entry(word))
                .expect(word),
        }
    }
    let read = log.recent(VAULT_ACTIONS.len()).unwrap();
    assert_eq!((read.entries.len(), read.damaged), (VAULT_ACTIONS.len(), 0));
}
