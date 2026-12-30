//! What the page "Vault" says about what locks the vault beside the time
//! without use, on this machine and right now (`docs/SPEC.md`, "Erst gehört,
//! dann geglaubt"): which of the two sources of a screen lock stands, whether a
//! lock was heard there, and which time holds until then.
//!
//! The page claims nothing the core did not say. That Mimir listens is not
//! that a locker tells it anything: the two are said apart.

use mimir_proto::VaultLocking;
use rust_i18n::t;

/// Whether one of the two sources of a screen lock stands.
pub(super) fn listens(locking: &VaultLocking) -> bool {
    locking.screen_lock_watched || locking.screen_saver_watched
}

/// What this run notices, sentence by sentence.
///
/// Why no screen lock is noticed is said as the core knows it: a run that was
/// started not to listen (a run a test drives) says that, and only one that
/// tried and could not reach anybody says so.
pub(super) fn sentences(locking: &VaultLocking) -> Vec<String> {
    if !listens(locking) {
        let not_asked = locking.screen_lock_not_asked;
        return vec![match (locking.suspend_watched, not_asked) {
            (true, true) => t!("vault.auto_lock_screen_not_asked").into_owned(),
            (true, false) => t!("vault.auto_lock_screen_not_noticed").into_owned(),
            (false, true) => t!("vault.auto_lock_nothing_not_asked").into_owned(),
            (false, false) => t!("vault.auto_lock_nothing_noticed").into_owned(),
        }];
    }
    let mut said = Vec::new();
    if locking.screen_lock_watched {
        said.push(t!("vault.auto_lock_screen_noticed").into_owned());
        if locking.screen_saver_watched {
            said.push(t!("vault.auto_lock_saver_too").into_owned());
        }
    } else {
        said.push(t!("vault.auto_lock_saver_alone").into_owned());
        // logind would say the suspend as well.
        said.push(if locking.suspend_watched {
            t!("vault.auto_lock_suspend_by_clocks").into_owned()
        } else {
            t!("vault.auto_lock_suspend_not_noticed").into_owned()
        });
    }
    said.push(if locking.screen_lock_heard {
        t!("vault.auto_lock_lock_heard").into_owned()
    } else {
        t!("vault.auto_lock_lock_not_heard").into_owned()
    });
    said
}
