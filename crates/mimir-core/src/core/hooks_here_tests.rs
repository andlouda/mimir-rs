//! Tests of the look at the places of the hooks ([`super`]).

use super::*;

fn entry(event: &str, command: &str) -> String {
    format!(
        r#"{{"hooks":{{"{event}":[{{"hooks":[{{"type":"command","command":"{command}"}}]}}]}}}}"#
    )
}

/// The production change this fails for: a file nobody can read passing
/// for one without hooks, a checking hook alone for one that reports, or
/// an entry in the second file not counting.
#[test]
fn hooks_are_expected_unless_the_files_say_that_there_are_none() {
    let place = tempfile::tempdir().unwrap();
    let (user, own) = (place.path().join("user"), place.path().join("own"));
    let files = [user.clone(), own.clone()];
    let may_report = |files: &[PathBuf]| may_report(files, &[], &Heard::default());
    assert!(!may_report(&files), "no file");
    for (text, reports) in [
        (entry("PreToolUse", "/opt/mimir-hook check"), false),
        (entry("Stop", "/opt/another"), false),
        (entry("Stop", "/opt/mimir-hook"), true),
        (entry("UserPromptSubmit", "/opt/mimir-hook"), true),
        ("no settings".to_owned(), true),
    ] {
        for file in [&user, &own] {
            std::fs::write(file, &text).unwrap();
            assert_eq!(may_report(&files), reports, "{text}");
            std::fs::remove_file(file).unwrap();
        }
    }
}

/// A program called `claude` that does nothing, and its end with the test.
struct Running(std::process::Child);

impl Running {
    fn start(place: &Path, project: &Path, configured: Option<&Path>) -> Self {
        note_the_clock();
        let program = place.join("claude");
        if !program.exists() {
            std::os::unix::fs::symlink("/bin/sleep", &program).unwrap();
        }
        let mut command = std::process::Command::new("/bin/sh");
        // A shell that stays above it, as in a pane.
        command.args(["-c", r#""$1" 300; :"#, "sh"]).arg(program);
        command.env("HOME", place.join("home")).current_dir(project);
        if let Some(configured) = configured {
            command.env("CLAUDE_CONFIG_DIR", configured);
        }
        let running = Self(command.spawn().unwrap());
        for _ in 0..500 {
            if agents_below(running.0.id()).is_some_and(|agents| !agents.is_empty()) {
                return running;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the agent was never found");
    }

    /// Whether a hook may report in its pane, if this was heard before.
    fn reports(&self, set_up: &[PathBuf], heard: &[Option<u32>]) -> bool {
        let mut all = Heard::default();
        heard.iter().for_each(|sender| all.note(*sender));
        let agents = agents_below(self.0.id()).expect("they can be looked at");
        assert_eq!(agents.len(), 1, "{agents:?}");
        may_report(set_up, &agents, &all)
    }

    fn agent(&self) -> u32 {
        agents_below(self.0.id()).expect("looked at")[0].process
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let agent = agents_below(self.0.id()).unwrap_or_default();
        for one in agent {
            if let Some(process) = rustix::process::Pid::from_raw(one.process.cast_signed()) {
                let _ = rustix::process::kill_process(process, rustix::process::Signal::KILL);
            }
        }
        let _ = self.0.wait();
    }
}

fn write(file: &Path, text: &str) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

/// Finding L1. The production change this fails for: one of the places a
/// running Claude Code takes its hooks from not being looked at.
#[test]
fn each_place_the_running_agent_reads_is_looked_at() {
    let reporting = entry("Stop", "/opt/mimir-hook");
    for at in [
        "home/.claude/settings.json",
        "configured/settings.json",
        "work/project/.claude/settings.json",
        "work/project/.claude/settings.local.json",
        "work/.claude/settings.json",
    ] {
        for holds in [false, true] {
            let place = tempfile::tempdir().unwrap();
            let place = place.path().canonicalize().unwrap();
            let project = place.join("work/project");
            std::fs::create_dir_all(&project).unwrap();
            write(&place.join(at), if holds { &reporting } else { "{}" });
            let configured = place.join("configured");
            let is_configured = at.starts_with("configured");
            // What was written before it started is no change.
            std::thread::sleep(Duration::from_millis(50));
            let configured = is_configured.then_some(configured.as_path());
            let running = Running::start(&place, &project, configured);
            assert_eq!(running.reports(&[], &[]), holds, "{at}");
        }
    }
}

/// Claude Code follows its settings while it runs: an entry that was taken
/// out asked before, and tells nothing any more. The production change this
/// fails for: the file of this moment being all that counts; or an agent
/// whose hook was heard passing for one that never reports.
#[test]
fn a_file_that_changed_under_the_agent_and_a_hook_that_was_heard_count() {
    let place = tempfile::tempdir().unwrap();
    let place = place.path().canonicalize().unwrap();
    let (own, user) = (
        place.join("own/settings.json"),
        place.join("home/.claude/settings.json"),
    );
    write(&own, "{}");
    write(&user, "{}");
    std::thread::sleep(Duration::from_millis(50));
    let running = Running::start(&place, &place, None);
    let set_up = [own.clone()];
    assert!(!running.reports(&set_up, &[]));
    let mut gone = std::process::Command::new("/bin/true").spawn().unwrap();
    gone.wait().unwrap();
    assert!(running.reports(&set_up, &[None]), "by whom is not known");
    assert!(running.reports(&set_up, &[Some(running.agent()), Some(gone.id())]));
    assert!(!running.reports(&set_up, &[Some(gone.id())]), "it is gone");
    drop(running);
    for file in [&own, &user] {
        std::thread::sleep(Duration::from_millis(50));
        let running = Running::start(&place, &place, None);
        assert!(!running.reports(&set_up, &[]), "an agent of its own");
        std::thread::sleep(Duration::from_millis(20));
        write(file, "{}");
        assert!(running.reports(&set_up, &[]), "{}", file.display());
        let past = std::process::Command::new("touch")
            .args(["-d", "2020-01-01"])
            .arg(file)
            .status();
        assert!(past.unwrap().success());
        assert!(running.reports(&set_up, &[]), "a time anybody can set");
    }
}

/// Finding L4 of the review of `0f95595d..bd596304`: an entry goes without the
/// file that is read now having changed. The production change this fails for:
/// the change of one place not being looked at, or the way it was made.
#[test]
fn every_way_an_entry_can_go_under_the_agent_counts() {
    let project = "work/project/.claude/settings.json";
    let user = "home/.claude/settings.json";
    for (what, at) in [
        ("written", project),
        ("written", "work/.claude/settings.local.json"),
        ("deleted", user),
        ("deleted", project),
        ("pointed elsewhere", user),
        ("its directory exchanged", user),
    ] {
        let place = tempfile::tempdir().unwrap();
        let place = place.path().canonicalize().unwrap();
        std::fs::create_dir_all(place.join("work/project")).unwrap();
        for file in [project, user, "work/.claude/settings.local.json"] {
            write(&place.join(file), "{}");
        }
        let (at, old) = (place.join(at), place.join("old/settings.json"));
        write(&old, "{}");
        if what == "pointed elsewhere" {
            std::fs::remove_file(&at).unwrap();
            write(&place.join("dotfiles/settings.json"), "{}");
            std::os::unix::fs::symlink(place.join("dotfiles/settings.json"), &at).unwrap();
        }
        std::thread::sleep(Duration::from_millis(50));
        let running = Running::start(&place, &place.join("work/project"), None);
        assert!(!running.reports(&[], &[]), "{what}: nothing yet");
        std::thread::sleep(Duration::from_millis(20));
        match what {
            "written" => write(&at, "{ }"),
            "deleted" => std::fs::remove_file(&at).unwrap(),
            "pointed elsewhere" => {
                let link = place.join("link");
                std::os::unix::fs::symlink(&old, &link).unwrap();
                std::fs::rename(&link, &at).unwrap();
            }
            _ => {
                let directory = at.parent().unwrap();
                std::fs::rename(directory, place.join("before")).unwrap();
                std::fs::rename(old.parent().unwrap(), directory).unwrap();
            }
        }
        assert!(running.reports(&[], &[]), "{what}: {}", at.display());
    }
}

/// A change looks older than it is where the clock of the machine was put
/// forward since. The production change this fails for: the time of a file
/// being held against the age of the agent as it stands.
#[test]
fn a_clock_that_was_set_makes_a_change_younger_than_it_looks() {
    let hour = Duration::from_secs(3600);
    let ahead = clock_is_ahead().expect("a clock");
    let was_set = |before: Duration| before.abs_diff(ahead);
    assert_eq!(was_set(ahead - hour), hour);
    note_the_clock();
    let now = clock_was_set_by().expect("the clock was noted");
    assert!(
        now < Duration::from_secs(60),
        "nobody sets it here: {now:?}"
    );
}

/// The production change this fails for: a form of the option not being
/// read, or the settings in the command line itself.
#[test]
fn the_settings_of_the_command_line_are_read_in_each_form() {
    let here = Path::new("/work");
    let named = |words: &[&str]| {
        let words: Vec<_> = words.iter().map(std::ffi::OsString::from).collect();
        settings_named(&words, here)
    };
    let file = |file: &str| (vec![PathBuf::from(file)], Vec::new());
    assert_eq!(
        named(&["claude", "--settings", "a.json"]),
        file("/work/a.json")
    );
    assert_eq!(named(&["claude", "--settings=/b.json"]), file("/b.json"));
    assert_eq!(
        named(&["claude", "--settings-x", "c"]),
        (Vec::new(), Vec::new())
    );
    let hook = entry("Stop", "/opt/mimir-hook");
    assert_eq!(
        named(&["claude", "--settings", &hook]),
        (Vec::new(), vec![hook.clone()])
    );
    assert_eq!(
        named(&["claude", "--settings={}"]),
        (Vec::new(), vec!["{}".to_owned()])
    );
}

/// The production change this fails for: more processes than are kept being
/// forgotten in silence.
#[test]
fn more_processes_than_are_kept_may_still_speak() {
    let mut heard = Heard::default();
    // No process has such a number.
    for number in 0..=MOST_HEARD as u32 {
        assert!(!heard.may_still_speak());
        heard.note(Some(u32::MAX - number));
    }
    assert!(heard.may_still_speak());
}
