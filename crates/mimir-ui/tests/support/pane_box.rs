//! What the tests of real boxes have in common (`pane_box.rs`,
//! `pane_box_sockets.rs`, `pane_box_linked.rs`, `pane_box_reach.rs`,
//! `pane_box_senders.rs`): a place with something in it
//! that no program in a box may see, and scripts that run in a box of the
//! built program.

// Each of them uses a part of it.
#![allow(dead_code)]

use std::ffi::OsStr;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::time::Duration;

use mimir_core::instance::Instance;
use mimir_core::pane_box::Boxes;
use mimir_core::pty::{Pty, PtyCommand, PtyEvent, PtySize};
use mimir_proto::Exit;
use mimir_testkit::skip;
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

pub const SIZE: PtySize = PtySize {
    columns: 100,
    rows: 30,
};
pub const PATIENCE: Duration = Duration::from_secs(20);

pub fn program() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_mimir"))
}

/// A home, a runtime directory and a place for tmux, each with something in
/// it that no program in a box may see.
pub struct Place(pub tempfile::TempDir);

impl Place {
    pub fn new() -> Self {
        // Not below `/tmp`: a box has one of its own.
        let place = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"));
        let place = Self(place.expect("a directory"));
        let variable = |name: &str| place.variable(name);
        let mimir = Instance::PRODUCTION;
        for directory in [
            mimir.data(variable),
            mimir.vault(variable),
            mimir.state(variable),
            mimir.runtime(variable),
        ] {
            let directory = directory.expect("a place");
            std::fs::create_dir_all(&directory).expect("made");
            std::fs::write(directory.join("seen-from-inside"), "x").expect("written");
        }
        let server = mimir.tmux_socket(variable, mimir_core::own_user());
        std::fs::create_dir_all(server.parent().expect("a directory")).expect("made");
        std::fs::write(server, "x").expect("written");
        place
    }

    pub fn variable(&self, name: &str) -> Option<String> {
        let at = |name: &str| self.0.path().join(name).to_str().map(str::to_owned);
        match name {
            "HOME" => at("home"),
            "XDG_RUNTIME_DIR" => at("run"),
            "TMUX_TMPDIR" => at("tmux"),
            _ => None,
        }
    }

    pub fn boxes(&self) -> Boxes {
        Boxes::new(program(), |name| self.variable(name))
    }

    /// Whether this machine makes boxes; says a skip where it does not.
    pub fn can(&self) -> bool {
        match self.boxes().can() {
            Ok(()) => true,
            // Only the machine's own no is a reason to skip.
            Err(why) => {
                assert!(why.is_machines(), "a box failed: {}", why.word());
                skip(&format!("this machine makes no box: {}", why.word()));
                false
            }
        }
    }

    /// Starts a script in a box, in a terminal as a pane has one. Without an
    /// agent for `ssh`: that of whoever runs the tests may lie in `/tmp`.
    pub fn start(&self, script: &str) -> (Pty, Receiver<PtyEvent>) {
        self.start_with_agent(script, "")
    }

    /// The same, with this as the socket of the agent.
    pub fn start_with_agent(&self, script: &str, agent: &str) -> (Pty, Receiver<PtyEvent>) {
        let words = ["/bin/sh", "-c", script].map(str::to_owned).to_vec();
        let words = self.boxes().command(words).expect("a command");
        let mut command = PtyCommand::new(&words[0]);
        for word in &words[1..] {
            command = command.arg(word);
        }
        for name in ["HOME", "XDG_RUNTIME_DIR", "TMUX_TMPDIR"] {
            command = command.env(name, self.variable(name).expect("a place"));
        }
        command = command
            .env("TMUX", "/x,1,0")
            .env("DISPLAY", ":9")
            .env("SSH_AUTH_SOCK", agent);
        Pty::spawn(command, SIZE).expect("a terminal")
    }

    /// What a script says in a box, and how the box ends.
    pub async fn says(&self, script: &str) -> (String, Exit) {
        let (_pty, mut events) = self.start(script);
        let (said, exit) = to_the_end(&mut events).await;
        (String::from_utf8_lossy(&said).replace("\r\n", "\n"), exit)
    }
}

/// A place whose machine makes boxes and has the interpreter the scripts of
/// `pane_box_reach.rs` and `pane_box_senders.rs` are written for. `None`,
/// said as a skip, where it does not.
pub fn with_python() -> Option<Place> {
    let place = Place::new();
    if !place.can() {
        return None;
    }
    if !std::path::Path::new("/usr/bin/python3").exists() {
        skip("no python3 to try the ways out with");
        return None;
    }
    Some(place)
}

/// What a script of the interpreter says in a box.
pub async fn python_says(place: &Place, code: &str, words: &[String]) -> String {
    let home = place.variable("HOME").expect("a home");
    std::fs::write(std::path::Path::new(&home).join("try.py"), code).expect("written");
    let script = format!("python3 -I \"$HOME/try.py\" {}", words.join(" "));
    place.says(&script).await.0
}

/// Everything that is said until the program has ended.
pub async fn to_the_end(events: &mut Receiver<PtyEvent>) -> (Vec<u8>, Exit) {
    let mut said = Vec::new();
    loop {
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(PtyEvent::Output(bytes))) => said.extend(bytes),
            Ok(Some(PtyEvent::Exited(exit))) => return (said, exit),
            Ok(Some(_)) => {}
            Ok(None) => panic!("no end: {}", String::from_utf8_lossy(&said)),
            Err(_) => panic!("too late: {}", String::from_utf8_lossy(&said)),
        }
    }
}

/// Reads on until this text was said.
pub async fn until(events: &mut Receiver<PtyEvent>, text: &str) -> Vec<u8> {
    let mut said: Vec<u8> = Vec::new();
    loop {
        let found = said.windows(text.len()).any(|part| part == text.as_bytes());
        if found {
            return said;
        }
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(PtyEvent::Output(bytes))) => said.extend(bytes),
            other => panic!("{other:?} after {}", String::from_utf8_lossy(&said)),
        }
    }
}

/// A place with a home, and a socket bound there at this name. `None`, said
/// as a skip, where the machine makes no box or the path is too long.
pub fn with_a_socket(name: &OsStr) -> Option<(Place, PathBuf, UnixListener)> {
    let place = Place::new();
    if !place.can() {
        return None;
    }
    let home = PathBuf::from(place.variable("HOME").expect("a home"));
    let at = home.join(name);
    std::fs::create_dir_all(at.parent().expect("a directory")).expect("made");
    match UnixListener::bind(&at) {
        Ok(listener) => Some((place, home, listener)),
        Err(error) => {
            skip(&format!("no socket at {}: {error}", at.display()));
            None
        }
    }
}

/// Whether a program in a box finds a socket at this name in the home. The
/// name is one `printf` writes.
pub async fn reaches(place: &Place, name: &str) -> bool {
    let script = format!("test -S \"$HOME/$(printf '{name}')\" && echo reached || echo gone");
    match place.says(&script).await.0.as_str() {
        "reached\n" => true,
        "gone\n" => false,
        other => panic!("{other}"),
    }
}
