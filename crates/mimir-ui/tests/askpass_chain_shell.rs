//! A way through several jump hosts for a user whose login shell is not
//! `/bin/sh` (`docs/SPEC.md`, "Ketten von Jump Hosts"; review of the patch
//! for chains, S3). A file of its own with one test: it changes `SHELL` of
//! this process, which every `ssh` it starts inherits.

#[path = "support/chain.rs"]
mod chain;
#[path = "support/askpass.rs"]
mod support;

use std::os::unix::fs::PermissionsExt;

use chain::*;
use support::*;

/// `ssh` hands a `ProxyCommand` to `$SHELL`. Here that is a shell that does
/// not become what it starts: it stays above the `ssh` of the next hop, and
/// the place of every `ssh` in the row of processes is another one. It also
/// notes that it ran.
///
/// Fails where the login through jump hosts is not given `SHELL=/bin/sh`
/// (`Chain::environment` in `connect_on`): then the user's shell runs the
/// lines, the helpers stand at shifted places, and each passphrase is asked
/// for in the pane (or, without the check in `asking_ssh`, one hop is given
/// the place of another).
#[tokio::test]
async fn the_lines_of_a_way_never_run_in_the_users_own_shell() {
    let Some(servers) = servers() else {
        return;
    };
    know(&servers, None);
    let ran = servers[3].path("users-shell-ran");
    let shell = servers[3].path("users-shell");
    std::fs::write(
        &shell,
        format!(
            "#!/bin/sh\n: >> {}\n/bin/sh \"$@\"\nexit $?\n",
            ran.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o700)).unwrap();
    // The only test of this program: nothing else reads the environment
    // meanwhile.
    std::env::set_var("SHELL", &shell);

    let mut mimir = mimir_for(&servers[3]);
    let profile = stored(&mimir, &servers).await;
    let pane = open_on_host(&mimir.core, &profile.id).await;
    let (said, ended) = until_there(&mut mimir.events, pane).await;

    assert_eq!(ended, None, "{said}");
    assert!(!said.contains("Enter passphrase"), "{said}");
    assert_eq!(logins(&servers), [1, 1, 1, 1]);
    assert_eq!(mimir.logged(), vec![given(&profile.id); 4]);
    assert!(!ran.exists(), "the user's shell ran a line of the way");
}
