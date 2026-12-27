//! The record of what the agents did ("Aufzeichnung der Agenten" in
//! docs/SPEC.md): the line a hook sends, the three levels, the store on
//! disk with its modes, limits and real deletion, private keys blacked out,
//! and what a client may read of a pane that is or was isolated.

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

use mimir_core::guard::{Call, Verdict};
use mimir_core::record::{
    self, check_entry, read_record_line, AgentRecord, RecordLimits, RecordLine, RecordRate,
    RecordSite, RecordStore, MAX_CLIENT_BYTES, MAX_PER_SECOND, MAX_RECORD_LINE, MAX_SUBJECT,
    MAX_TEXT,
};
use mimir_core::store::testing::RawStore;
use mimir_core::store::Store;
use mimir_proto::{PaneId, RecordEntry, RecordLevel, RecordScope};
use serde_json::{json, Value};

const MARK: &str = "0123456789abcdef0123456789abcdef";
const PROFILE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER_PROFILE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const DAY: u64 = 24 * 60 * 60 * 1000;
const NOW: u64 = 1_800_000_000_000;
const KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQ\n-----END OPENSSH PRIVATE KEY-----\n";
const KEY_BODY: &str = "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQ";

fn line(record: Value) -> Vec<u8> {
    serde_json::to_vec(&json!({"v": 1, "mark": MARK, "record": record})).unwrap()
}

fn parsed(record: Value) -> Option<AgentRecord> {
    match read_record_line(&line(record)) {
        RecordLine::Record { record, .. } => Some(*record),
        _ => None,
    }
}

fn tool_use(command: &str) -> AgentRecord {
    parsed(json!({
        "event": "PostToolUse",
        "tool_name": "Bash",
        "subject": command,
        "tool_use_id": "toolu_01",
        "session_id": "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10",
        "duration_ms": 120,
    }))
    .expect("a record line")
}

fn entry(pane: u64, time: u64, subject: &str) -> RecordEntry {
    tool_use(subject)
        .entry(RecordLevel::Actions, pane, &RecordSite::Local, time)
        .expect("kept at the level of what was done")
}

fn store(directory: &Path) -> RecordStore {
    RecordStore::open(&directory.join("record")).expect("a store")
}

fn mode(path: &Path) -> u32 {
    std::fs::symlink_metadata(path).unwrap().mode() & 0o777
}

/// Every byte of every file below a directory.
fn all_bytes(path: &Path) -> Vec<u8> {
    let mut all = Vec::new();
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                all.extend(all_bytes(&path));
            } else if let Ok(bytes) = std::fs::read(&path) {
                all.extend(bytes);
            }
        }
    }
    all
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

// The line on the socket.

#[test]
fn a_record_line_is_read_strictly_and_anything_else_drops_it_whole() {
    let record = tool_use("cargo test");
    assert_eq!(record.event, "PostToolUse");
    assert_eq!(record.tool_name.as_deref(), Some("Bash"));
    assert_eq!(record.subject.as_deref(), Some("cargo test"));
    assert_eq!(record.duration_ms, Some(120));

    // A line of an event or a check is not one of the record.
    let event =
        br#"{"v":1,"mark":"0123456789abcdef0123456789abcdef","event":{"hook_event_name":"Stop"}}"#;
    assert!(matches!(read_record_line(event), RecordLine::NotARecord));
    assert!(matches!(
        read_record_line(b"no json"),
        RecordLine::NotARecord
    ));

    let base = json!({"event": "PostToolUse", "tool_name": "Bash", "subject": "ls"});
    let with = |key: &str, value: Value| {
        let mut record = base.clone();
        record[key] = value;
        record
    };
    // No environment, no output, no content of a file, nothing unknown.
    for forged in [
        with("env", json!({"AWS_SECRET_ACCESS_KEY": "x"})),
        with("environment", json!("PATH=/usr/bin")),
        with("tool_response", json!({"stdout": "secret"})),
        with("tool_input", json!({"command": "ls", "content": "x"})),
        with("content", json!("x")),
        with("cwd", json!("/home/dev")),
        with(
            "transcript_path",
            json!("/home/dev/.claude/projects/x/s.jsonl"),
        ),
        // Fields of another form.
        with("tool_name", json!("Bash; rm -rf /")),
        with("tool_name", json!(42)),
        with("tool_use_id", json!("has space")),
        with("agent_type", json!("a b")),
        with("session_id", json!("under_score")),
        with("source", json!("Startup")),
        with("reason", json!("prompt input exit")),
        with("duration_ms", json!(-1)),
        with("duration_ms", json!(1.5)),
        with("duration_ms", json!("12")),
        with("subject", json!("x".repeat(MAX_SUBJECT + 1))),
        // A text only where an event carries one, and not too long.
        with("text", json!("hello")),
        // An event the record does not take.
        with("event", json!("PreToolUse")),
        with("event", json!("Notification")),
        with("event", json!("postToolUse")),
    ] {
        assert!(parsed(forged.clone()).is_none(), "{forged}");
    }
    let mut prompt = json!({"event": "UserPromptSubmit", "text": "x".repeat(MAX_TEXT + 1)});
    assert!(parsed(prompt.clone()).is_none());
    prompt["text"] = json!("x".repeat(MAX_TEXT));
    assert!(parsed(prompt).is_some());

    // The frame of the line: version, mark, nothing beside.
    let record = json!({"event": "SessionStart", "source": "startup"});
    for frame in [
        json!({"v": 2, "mark": MARK, "record": record}),
        json!({"mark": MARK, "record": record}),
        json!({"v": 1, "mark": "not a mark", "record": record}),
        json!({"v": 1, "record": record}),
        json!({"v": 1, "mark": MARK, "record": record, "event": {"hook_event_name": "Stop"}}),
        json!({"v": 1, "mark": MARK, "record": "SessionStart"}),
    ] {
        let bytes = serde_json::to_vec(&frame).unwrap();
        assert!(
            matches!(read_record_line(&bytes), RecordLine::Unreadable),
            "{frame}"
        );
    }
    // Too long for a line, whatever it holds.
    let long = line(json!({"event": "PostToolUse", "subject": "y".repeat(MAX_RECORD_LINE)}));
    assert!(matches!(read_record_line(&long), RecordLine::Unreadable));
}

// The three levels.

#[test]
fn off_keeps_nothing_what_was_done_keeps_no_prompt_and_prompts_keep_them() {
    let site = RecordSite::Host(PROFILE.to_owned());
    let prompt = parsed(json!({"event": "UserPromptSubmit", "text": "deploy to prod"})).unwrap();
    let stop = parsed(json!({"event": "Stop", "text": "All done."})).unwrap();
    let subagent = parsed(json!({
        "event": "SubagentStop",
        "agent_id": "agent_1",
        "agent_type": "general-purpose",
        "text": "Found it.",
    }))
    .unwrap();
    let tool = tool_use("make");

    for record in [&prompt, &stop, &subagent, &tool] {
        assert_eq!(record.clone().entry(RecordLevel::Off, 1, &site, NOW), None);
    }
    // What was done: no prompt event at all, no text anywhere.
    assert_eq!(
        prompt.clone().entry(RecordLevel::Actions, 1, &site, NOW),
        None
    );
    assert_eq!(
        stop.clone().entry(RecordLevel::Actions, 1, &site, NOW),
        None
    );
    let kept = subagent
        .clone()
        .entry(RecordLevel::Actions, 1, &site, NOW)
        .unwrap();
    assert_eq!(kept.text, None);
    assert_eq!(kept.agent_type.as_deref(), Some("general-purpose"));
    assert!(kept.from_host);
    assert_eq!(kept.profile.as_deref(), Some(PROFILE));
    let kept = tool
        .clone()
        .entry(RecordLevel::Actions, 1, &site, NOW)
        .unwrap();
    assert_eq!(kept.ok, Some(true));
    assert_eq!(kept.subject.as_deref(), Some("make"));

    // With prompts and answers: the texts are kept.
    let kept = prompt.entry(RecordLevel::Prompts, 1, &site, NOW).unwrap();
    assert_eq!(kept.text.as_deref(), Some("deploy to prod"));
    let kept = stop.entry(RecordLevel::Prompts, 1, &site, NOW).unwrap();
    assert_eq!(kept.text.as_deref(), Some("All done."));
    let kept = subagent.entry(RecordLevel::Prompts, 1, &site, NOW).unwrap();
    assert_eq!(kept.text.as_deref(), Some("Found it."));

    // A failure is one.
    let failed = parsed(json!({"event": "PostToolUseFailure", "tool_name": "Bash"})).unwrap();
    let kept = failed
        .entry(RecordLevel::Actions, 1, &RecordSite::Local, NOW)
        .unwrap();
    assert_eq!(kept.ok, Some(false));
    assert!(!kept.from_host);

    // The events a setup writes for each level.
    assert!(record::events_for(RecordLevel::Off).is_empty());
    assert!(!record::events_for(RecordLevel::Actions).contains(&"UserPromptSubmit"));
    assert!(record::events_for(RecordLevel::Prompts).contains(&"UserPromptSubmit"));
}

#[test]
fn a_prompt_never_reaches_the_disk_below_the_level_of_prompts() {
    let place = tempfile::tempdir().unwrap();
    let store = store(place.path());
    let secret_prompt = "the password is hunter2-prompt";
    let secret_answer = "the answer holds hunter2-answer";
    for (event, text) in [
        ("UserPromptSubmit", secret_prompt),
        ("Stop", secret_answer),
        ("SubagentStop", secret_answer),
    ] {
        let record = parsed(json!({"event": event, "text": text})).unwrap();
        for level in [RecordLevel::Off, RecordLevel::Actions] {
            if let Some(entry) = record.clone().entry(level, 4, &RecordSite::Local, NOW) {
                store.append(&entry, NOW).unwrap();
            }
        }
    }
    let bytes = all_bytes(place.path());
    assert!(!contains(&bytes, "hunter2"), "a text reached the disk");
}

// The store.

#[test]
fn the_store_is_for_its_owner_alone_and_follows_no_link() {
    let place = tempfile::tempdir().unwrap();
    let store = store(place.path());
    store.append(&entry(3, NOW, "ls"), NOW).unwrap();
    let mut remote = entry(4, NOW, "ls");
    remote.profile = Some(PROFILE.to_owned());
    store.append(&remote, NOW).unwrap();
    store.seal(3, true, NOW).unwrap();

    let root = place.path().join("record");
    assert_eq!(mode(&root), 0o700);
    for directory in ["local", &format!("host-{PROFILE}"), "seals"] {
        assert_eq!(mode(&root.join(directory)), 0o700, "{directory}");
    }
    assert_eq!(mode(&root.join("local").join("pane-3.jsonl")), 0o600);
    assert_eq!(
        mode(&root.join(format!("host-{PROFILE}")).join("pane-4.jsonl")),
        0o600
    );
    assert_eq!(mode(&root.join("seals").join("pane-3")), 0o600);

    // An open directory is refused, and so is a link in the place of one.
    let open = place.path().join("open");
    std::fs::create_dir(&open).unwrap();
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(RecordStore::open(&open).is_err());
    let linked = place.path().join("linked");
    std::os::unix::fs::symlink(&root, &linked).unwrap();
    assert!(RecordStore::open(&linked).is_err());
    assert!(RecordStore::open(Path::new("relative")).is_err());

    // A link at the place of the file of a pane is never followed.
    let victim = place.path().join("victim");
    std::fs::write(&victim, b"untouched").unwrap();
    std::os::unix::fs::symlink(&victim, root.join("local").join("pane-9.jsonl")).unwrap();
    assert!(store.append(&entry(9, NOW, "ls"), NOW).is_err());
    assert_eq!(std::fs::read(&victim).unwrap(), b"untouched");

    // A profile that is no id names no directory.
    let mut strange = entry(5, NOW, "ls");
    strange.profile = Some("../../etc".to_owned());
    assert!(store.append(&strange, NOW).is_err());
}

// Changed with finding M5 of the audit of the hooks on hosts (was
// `a_pane_keeps_two_files_at_most_and_the_store_keeps_its_size`): the old
// test held fast that 200 lines within a moment push the first ones out
// ("the oldest went with their file"), which is how the recorded party
// washed its own record. Now the first ones stay and what is beyond the
// budget of the hour is counted. Fails without the call of
// `self.charged(..)` in `RecordStore::append`.
#[test]
fn a_pane_keeps_the_budget_of_its_hour_and_the_store_keeps_its_size() {
    let place = tempfile::tempdir().unwrap();
    let limits = RecordLimits {
        file_bytes: 4096,
        store_bytes: 20_000,
        age_ms: 30 * DAY,
    };
    let store = RecordStore::with_limits(&place.path().join("record"), limits).unwrap();
    let local = place.path().join("record").join("local");
    for at in 0..200 {
        store
            .append(
                &entry(1, NOW + at, &format!("command number {at:04}")),
                NOW + at,
            )
            .unwrap();
    }
    let files: Vec<_> = std::fs::read_dir(&local)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().into_string().unwrap())
        .collect();
    // All of it within one hour: a quarter of a file at most, in one file.
    assert_eq!(files, ["pane-1.jsonl"]);
    let kept = std::fs::metadata(local.join("pane-1.jsonl")).unwrap().len();
    assert!(kept <= 4096 / 4, "{kept}");
    // The first entries are there; the flood pushed nothing out, and what
    // came beyond the budget was counted and not stored.
    let read = store
        .read(&RecordScope::Pane { pane: PaneId(1) }, NOW + 200, 5000)
        .unwrap();
    assert_eq!(
        read.entries.first().unwrap().subject.as_deref(),
        Some("command number 0000")
    );
    assert!(read
        .entries
        .iter()
        .all(|entry| entry.subject.as_deref() != Some("command number 0199")));
    assert!(read
        .entries
        .windows(2)
        .all(|two| two[0].time <= two[1].time));
    let limited = store.limited();
    assert_eq!(limited.len(), 1);
    assert_eq!(limited[0].pane, Some(1));
    assert_eq!(limited[0].note.over_budget, 200 - read.entries.len() as u64);
    assert_eq!(limited[0].note.over_budget_at, Some(NOW + 199));
    assert_eq!(limited[0].note.pushed_out, 0);

    // Many panes: the store as a whole stays below its limit once tidied.
    for pane in 10..40 {
        for at in 0..20 {
            store
                .append(&entry(pane, NOW + at, "a command of some length"), NOW + at)
                .unwrap();
        }
    }
    store.tidy(NOW + 100);
    assert!(store.bytes() <= 20_000, "{}", store.bytes());
}

#[test]
fn entries_older_than_the_age_limit_are_not_read_and_go_when_tidied() {
    let place = tempfile::tempdir().unwrap();
    let store = store(place.path());
    let old = NOW - 31 * DAY;
    store.append(&entry(2, old, "old-command"), old).unwrap();
    store
        .append(&entry(2, NOW - DAY, "new-command"), NOW - DAY)
        .unwrap();
    let read = store
        .read(&RecordScope::Pane { pane: PaneId(2) }, NOW, 100)
        .unwrap();
    let subjects: Vec<_> = read
        .entries
        .iter()
        .map(|entry| entry.subject.clone().unwrap())
        .collect();
    assert_eq!(subjects, ["new-command"]);
    store.tidy(NOW);
    assert!(!contains(&all_bytes(place.path()), "old-command"));
    assert!(contains(&all_bytes(place.path()), "new-command"));
}

#[test]
fn deleting_removes_the_files_not_only_a_mark() {
    let place = tempfile::tempdir().unwrap();
    let store = store(place.path());
    let mut on_host = entry(7, NOW, "first-vm-cmd");
    on_host.profile = Some(PROFILE.to_owned());
    let mut on_other = entry(8, NOW, "second-vm-cmd");
    on_other.profile = Some(OTHER_PROFILE.to_owned());
    for kept in [&entry(6, NOW, "local-command"), &on_host, &on_other] {
        store.append(kept, NOW).unwrap();
    }
    store.seal(6, true, NOW).unwrap();

    // One pane.
    assert_eq!(
        store
            .delete(&RecordScope::Pane { pane: PaneId(6) })
            .unwrap(),
        1
    );
    let bytes = all_bytes(place.path());
    assert!(!contains(&bytes, "local-command"));
    assert!(contains(&bytes, "first-vm-cmd"));
    assert!(!place.path().join("record/local/pane-6.jsonl").exists());
    assert!(store
        .read(&RecordScope::Pane { pane: PaneId(6) }, NOW, 10)
        .unwrap()
        .entries
        .is_empty());
    // The seal stays: it holds a time and nothing else, and keeps what
    // may come from clients.
    assert_eq!(store.sealed_through(6), u64::MAX);

    // One host, with its directory.
    store
        .delete(&RecordScope::Host {
            profile: Some(PROFILE.to_owned()),
        })
        .unwrap();
    assert!(!place.path().join(format!("record/host-{PROFILE}")).exists());
    let bytes = all_bytes(place.path());
    assert!(!contains(&bytes, "first-vm-cmd"));
    assert!(contains(&bytes, "second-vm-cmd"));

    // All of it.
    store.delete(&RecordScope::All {}).unwrap();
    assert!(!contains(&all_bytes(place.path()), "-cmd"));
    assert!(!contains(&all_bytes(place.path()), "local-command"));
    assert_eq!(store.bytes(), 0);
}

#[test]
fn private_keys_are_blacked_out_before_anything_is_written() {
    let place = tempfile::tempdir().unwrap();
    let store = store(place.path());
    let command = format!("cat <<'EOF' > key\n{KEY}EOF");
    let kept = entry(1, NOW, &command);
    assert!(kept.redacted);
    store.append(&kept, NOW).unwrap();
    let prompt = parsed(json!({"event": "UserPromptSubmit", "text": format!("use this {KEY}")}))
        .unwrap()
        .entry(RecordLevel::Prompts, 1, &RecordSite::Local, NOW)
        .unwrap();
    assert!(prompt.redacted);
    store.append(&prompt, NOW).unwrap();
    // Also one that reached the store without being cleaned first.
    let raw = RecordEntry {
        time: NOW,
        pane: 1,
        event: "PostToolUse".to_owned(),
        subject: Some(KEY.to_owned()),
        ..RecordEntry::default()
    };
    store.append(&raw, NOW).unwrap();
    assert!(!contains(&all_bytes(place.path()), KEY_BODY));
    let read = store
        .read(&RecordScope::Pane { pane: PaneId(1) }, NOW, 10)
        .unwrap();
    assert_eq!(read.entries.len(), 3);
    assert!(read.entries.iter().all(|entry| entry.redacted));
}

/// The key of an AI client in a command or a prompt, whole or cut short by the
/// bound of a subject: whoever reads the record would be let in with it
/// (finding N2 of the review of 27 December 2026).
#[test]
fn the_key_of_an_ai_client_is_never_written() {
    let key = mimir_core::client_keys::ClientKey::make().unwrap();
    let key = key.reveal();
    let place = tempfile::tempdir().unwrap();
    let store = store(place.path());
    let mut kept = vec![entry(1, NOW, &format!("MIMIR_CLIENT_KEY={key} claude"))];
    for ahead in [0, 460, 480, 1000] {
        let long = format!("{}{key}", " ".repeat(ahead));
        kept.push(entry(1, NOW, &long));
        let prompt = json!({"event": "UserPromptSubmit", "text": long});
        let prompt = parsed(prompt).unwrap();
        kept.extend(prompt.entry(RecordLevel::Prompts, 1, &RecordSite::Local, NOW));
    }
    assert!(kept[0].redacted);
    for entry in &kept {
        store.append(entry, NOW).unwrap();
    }
    assert!(!contains(&all_bytes(place.path()), &key[..22]));
}

#[test]
fn a_line_of_another_kind_is_passed_over_and_a_broken_one_is_counted() {
    let place = tempfile::tempdir().unwrap();
    let store = store(place.path());
    store.append(&entry(1, NOW, "ls"), NOW).unwrap();
    let file = place.path().join("record/local/pane-1.jsonl");
    let mut bytes = std::fs::read(&file).unwrap();
    bytes.extend_from_slice(b"{\"v\":1,\"kind\":\"terminal\",\"time\":1,\"output\":\"x\"}\n");
    bytes.extend_from_slice(b"not json at all\n");
    bytes.extend_from_slice(
        b"{\"v\":1,\"kind\":\"agent\",\"time\":1,\"pane\":1,\"event\":\"X\",\"bogus\":1}\n",
    );
    std::fs::write(&file, bytes).unwrap();
    store.append(&entry(1, NOW + 1, "pwd"), NOW + 1).unwrap();
    let read = store
        .read(&RecordScope::Pane { pane: PaneId(1) }, NOW + 1, 10)
        .unwrap();
    assert_eq!(read.entries.len(), 2);
    assert_eq!(read.other, 1);
    assert_eq!(read.damaged, 2);
}

// Isolation is about the reach of AI, not about recording.

#[test]
fn an_isolated_pane_is_recorded_and_nothing_of_it_reaches_a_client() {
    let place = tempfile::tempdir().unwrap();
    let store = store(place.path());
    store.seal(5, true, NOW).unwrap();
    store
        .append(&entry(5, NOW + 1, "while-isolated"), NOW + 1)
        .unwrap();

    // The window sees it.
    let read = store
        .read(&RecordScope::Pane { pane: PaneId(5) }, NOW + 2, 10)
        .unwrap();
    assert_eq!(read.entries.len(), 1);
    // A client gets nothing, not even that there is something.
    let told = store.read_for_client(5, NOW + 2, 50).unwrap();
    assert!(told.entries.is_empty());
    assert!(told.complete);
    let never = store.read_for_client(99, NOW + 2, 50).unwrap();
    assert_eq!(told, never);
}

#[test]
fn a_pane_isolated_later_takes_its_earlier_record_out_of_reach_for_good() {
    let place = tempfile::tempdir().unwrap();
    let store = store(place.path());
    store.append(&entry(6, NOW, "before"), NOW).unwrap();
    assert_eq!(store.read_for_client(6, NOW, 50).unwrap().entries.len(), 1);

    // Isolated: nothing, the earlier entry neither.
    store.seal(6, true, NOW + 10).unwrap();
    store
        .append(&entry(6, NOW + 20, "during"), NOW + 20)
        .unwrap();
    assert!(store
        .read_for_client(6, NOW + 30, 50)
        .unwrap()
        .entries
        .is_empty());

    // Lifted: only what comes after; before and during stay hidden, also
    // for a store opened anew (another run).
    store.seal(6, false, NOW + 40).unwrap();
    store
        .append(&entry(6, NOW + 50, "after"), NOW + 50)
        .unwrap();
    let again = RecordStore::open(&place.path().join("record")).unwrap();
    let told = again.read_for_client(6, NOW + 60, 50).unwrap();
    let subjects: Vec<_> = told
        .entries
        .iter()
        .map(|entry| entry.subject.clone().unwrap())
        .collect();
    assert_eq!(subjects, ["after"]);
    assert!(!told.complete);
    // The window still sees all three.
    assert_eq!(
        again
            .read(&RecordScope::Pane { pane: PaneId(6) }, NOW + 60, 10)
            .unwrap()
            .entries
            .len(),
        3
    );

    // Lifting without a seal (the isolation was not heard) hides all
    // before it as well.
    store.append(&entry(8, NOW, "unheard"), NOW).unwrap();
    store.seal(8, false, NOW + 5).unwrap();
    assert!(store
        .read_for_client(8, NOW + 6, 50)
        .unwrap()
        .entries
        .is_empty());

    // A seal that cannot be read counts as isolated.
    store.append(&entry(9, NOW, "x"), NOW).unwrap();
    let seal = place.path().join("record/seals/pane-9");
    std::fs::write(&seal, b"garbage").unwrap();
    std::fs::set_permissions(&seal, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(store
        .read_for_client(9, NOW + 1, 50)
        .unwrap()
        .entries
        .is_empty());
}

#[test]
fn a_client_gets_a_bounded_number_of_entries_and_bytes() {
    let place = tempfile::tempdir().unwrap();
    let store = store(place.path());
    for at in 0..300 {
        store
            .append(&entry(1, NOW + at, &"z".repeat(1000)), NOW + at)
            .unwrap();
    }
    let told = store.read_for_client(1, NOW + 300, 200).unwrap();
    assert!(!told.complete);
    assert!(told.entries.len() <= 200);
    let bytes: usize = told
        .entries
        .iter()
        .map(|entry| serde_json::to_vec(entry).unwrap().len())
        .sum();
    assert!(bytes <= MAX_CLIENT_BYTES, "{bytes}");
    // The newest are the ones that are told.
    assert_eq!(told.entries.last().unwrap().time, NOW + 299);
    let few = store.read_for_client(1, NOW + 300, 3).unwrap();
    assert_eq!(few.entries.len(), 3);
}

#[test]
fn a_pane_floods_no_more_than_its_rate() {
    let mut rate = RecordRate::default();
    let start = Instant::now();
    let taken = (0..200).filter(|_| rate.take(1, start)).count();
    assert_eq!(taken, MAX_PER_SECOND as usize);
    // Another pane has its own.
    assert!(rate.take(2, start));
    // A second later there is room again.
    assert!(rate.take(1, start + Duration::from_secs(1)));
}

#[test]
fn a_verdict_is_kept_only_for_a_denial_or_a_question() {
    let call = Call {
        tool: "Read",
        fields: vec![("file_path", "/home/dev/.ssh/id_ed25519".to_owned())],
    };
    let site = RecordSite::Local;
    assert_eq!(
        check_entry(&call, &Verdict::NONE, RecordLevel::Actions, 1, &site, NOW),
        None
    );
    assert_eq!(
        check_entry(
            &call,
            &Verdict::deny("ssh_files"),
            RecordLevel::Off,
            1,
            &site,
            NOW
        ),
        None
    );
    let kept = check_entry(
        &call,
        &Verdict::deny("ssh_files"),
        RecordLevel::Actions,
        1,
        &site,
        NOW,
    )
    .unwrap();
    assert_eq!(kept.event, record::CHECK_EVENT);
    assert_eq!(kept.tool.as_deref(), Some("Read"));
    assert_eq!(kept.subject.as_deref(), Some("/home/dev/.ssh/id_ed25519"));
    assert_eq!(kept.verdict.as_deref(), Some("deny"));
    assert_eq!(kept.rule.as_deref(), Some("ssh_files"));
}

#[test]
fn the_level_of_this_machine_is_an_entry_and_what_was_done_without_one() {
    let place = tempfile::tempdir().unwrap();
    let data = Store::open(&place.path().join("data")).unwrap();
    assert_eq!(record::local_level_in(&data), RecordLevel::Actions);
    record::set_local_level_in(&data, RecordLevel::Off).unwrap();
    assert_eq!(record::local_level_in(&data), RecordLevel::Off);
    record::set_local_level_in(&data, RecordLevel::Prompts).unwrap();
    assert_eq!(record::local_level_in(&data), RecordLevel::Prompts);
    // One entry, changed in place.
    let listing = data.raw_list::<Value>(record::LEVEL_KIND).unwrap();
    assert_eq!(listing.entries.len(), 1);
}

#[test]
fn a_profile_without_the_level_records_what_was_done() {
    let profile: mimir_proto::ssh::SshProfile = serde_json::from_value(json!({
        "id": PROFILE, "name": "vm", "host": "vm", "port": 22, "user": "dev",
        "auth": "agent", "key_path": "", "jump": null, "tmux": true,
        "agent_host": true, "layout_on_host": false, "shell": "host",
        "shell_settings": "", "clipboard_write": false, "hooks": true,
    }))
    .unwrap();
    assert_eq!(profile.hooks_record, RecordLevel::Actions);
    // The default is left out of the message, so that it reads as before.
    let written = serde_json::to_value(&profile).unwrap();
    assert!(written.get("hooks_record").is_none());
    let mut off = profile;
    off.hooks_record = RecordLevel::Off;
    assert_eq!(serde_json::to_value(&off).unwrap()["hooks_record"], "off");
}
