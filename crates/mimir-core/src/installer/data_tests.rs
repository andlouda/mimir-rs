//! Mimir's own tmux server counts as a Mimir that runs when its data is to
//! be removed (finding SF-4 of the audit of 25 December 2026).
//!
//! No tmux is started here: what the uninstall asks is whether the kernel
//! lists a socket at the path tmux gives its server, and a socket the test
//! binds there is listed like tmux's own. Everything lies below a
//! temporary directory, the place of tmux's sockets included, so the
//! user's own server is never looked at.

use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};

use super::data::names_this_socket;
use super::*;
use crate::instance::Instance;

/// A home, a runtime directory and a place for tmux's sockets, all the
/// test's own.
struct World {
    root: tempfile::TempDir,
    layout: Layout,
}

fn make_directory(path: &Path) {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .unwrap();
}

impl World {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("a temporary directory");
        let home = root.path().join("home");
        make_directory(&home);
        make_directory(&root.path().join("run"));
        let layout = layout(|name| (name == "HOME").then(|| home.display().to_string())).unwrap();
        Self { root, layout }
    }

    fn variable(&self, name: &str) -> Option<String> {
        let below = |part: &str| Some(self.root.path().join(part).display().to_string());
        match name {
            "HOME" => Some(self.layout.home.display().to_string()),
            "XDG_RUNTIME_DIR" => below("run"),
            "TMUX_TMPDIR" => below("tmux"),
            _ => None,
        }
    }

    /// The data of the production instance, with something in it.
    fn with_data(&self) -> PathBuf {
        let data = Instance::PRODUCTION
            .data(|name: &str| self.variable(name))
            .unwrap();
        make_directory(&data);
        std::fs::write(data.join("device"), "data").unwrap();
        data
    }

    /// Where tmux would put the socket of Mimir's server, its directory
    /// made.
    fn tmux_socket(&self) -> PathBuf {
        let user = rustix::process::getuid().as_raw();
        let socket = Instance::PRODUCTION.tmux_socket(|name: &str| self.variable(name), user);
        make_directory(socket.parent().unwrap());
        socket
    }
}

/// Fails where `require_no_socket` asks only for sockets below the runtime
/// directory (remove the look at `tmux_socket` there): the server holds no
/// run lock and its socket is elsewhere, so "no Mimir runs" was the answer.
#[test]
fn while_mimirs_tmux_server_runs_no_data_is_removed() {
    let world = World::new();
    let mine = world.with_data();
    let data = Data::find(&world.layout, |name| world.variable(name)).unwrap();
    let socket = world.tmux_socket();
    assert_eq!(data.tmux_socket(), socket);
    // No server: nothing in the way.
    drop(data.quiet().unwrap());

    let server = UnixListener::bind(&socket).unwrap();
    let refused = data.quiet().unwrap_err();
    assert_eq!(refused.code, Code::TmuxServerRuns);
    assert_eq!(refused.what, socket.display().to_string());
    drop(server);

    // The file of a server that ended is no server: the kernel lists none.
    assert!(socket.exists());
    let quiet = data.quiet().unwrap();
    // One that starts while the user thinks about the question is seen
    // before anything goes.
    std::fs::remove_file(&socket).unwrap();
    let server = UnixListener::bind(&socket).unwrap();
    let (removed, result) = data.remove(&quiet);
    assert_eq!(removed, Vec::<PathBuf>::new());
    assert_eq!(result.unwrap_err().code, Code::TmuxServerRuns);
    assert_eq!(std::fs::read_to_string(mine.join("device")).unwrap(), "data");
    drop(server);
    let (removed, result) = data.remove(&quiet);
    assert_eq!(result, Ok(()));
    assert!(removed.contains(&mine) && !mine.exists());
}

/// Only the server's own socket counts, by its whole path: not another
/// server of tmux beside it, not one of another user or instance.
#[test]
fn only_the_socket_of_mimirs_own_server_is_meant() {
    let list = b"Num       RefCount Protocol Flags    Type St Inode Path\n\
        0000000000000000: 00000002 00000000 00010000 0001 01 1 /tmp/tmux-1000/default\n\
        0000000000000000: 00000002 00000000 00010000 0001 01 2 /tmp/tmux-1000/mimir-dev\n\
        0000000000000000: 00000002 00000000 00010000 0001 01 3 /tmp/tmux-1001/mimir\n\
        0000000000000000: 00000002 00000000 00010000 0001 01 4 @/tmp/tmux-1000/mimir\n\
        0000000000000000: 00000002 00000000 00010000 0001 01 5 /srv/t m/tmux-7/mimir\n";
    let names = |socket: &str| names_this_socket(list, Path::new(socket));
    assert!(!names("/tmp/tmux-1000/mimir"));
    assert!(names("/tmp/tmux-1000/mimir-dev"));
    assert!(names("/tmp/tmux-1001/mimir"));
    assert!(names("/srv/t m/tmux-7/mimir"), "a path with a blank");
    assert!(!names("/tmp/tmux-1000"));
}
