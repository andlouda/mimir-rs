//! Which `ssh` of a way asks, from the processes above its helper
//! (`asking_ssh`). Made-up processes; the real ones are in
//! `tests/askpass_chain.rs`.

use super::*;

fn process(number: u32) -> ProcessId {
    ProcessId::made(number, 1)
}

/// The helper, the `ssh` to hop 1, the one to hop 2, the one of the login,
/// and what started that.
fn way() -> Vec<ProcessId> {
    [90, 80, 70, 60, 1].map(process).to_vec()
}

#[test]
fn the_place_of_the_asking_ssh_is_the_number_of_ssh_between_it_and_the_login() {
    let all_ssh = |_: &[ProcessId], _: ProcessId| true;
    assert_eq!(asking_ssh(&way(), process(80), all_ssh), Some(0));
    assert_eq!(asking_ssh(&way(), process(70), all_ssh), Some(1));
    assert_eq!(asking_ssh(&way(), process(60), all_ssh), Some(2));
    // Not a descendant of the login, or the number of the login given to
    // another process since.
    assert_eq!(asking_ssh(&way(), process(50), all_ssh), None);
    assert_eq!(
        asking_ssh(&way(), process(60).an_earlier_one(), all_ssh),
        None
    );
}

/// Review of the patch for chains, S3: a shell that does not `exec` stands
/// between two `ssh`, and the helper of the `ssh` to hop N stood at the
/// place of hop N-1.
///
/// Fails where `asking_ssh` counts the processes without asking what they
/// are, or asks about others than those between the helper and the login.
#[test]
fn a_process_between_that_is_no_ssh_gives_no_place_at_all() {
    // Asked about exactly the processes between, and about the login.
    let asked = std::cell::RefCell::new(Vec::new());
    let noting = |between: &[ProcessId], login: ProcessId| {
        asked.borrow_mut().push((between.to_vec(), login));
        true
    };
    assert_eq!(asking_ssh(&way(), process(60), noting), Some(2));
    assert_eq!(
        asked.take(),
        [(vec![process(80), process(70)], process(60))]
    );
    // The login asks itself: nothing stands between.
    let noting = |between: &[ProcessId], _: ProcessId| between.is_empty();
    assert_eq!(asking_ssh(&way(), process(80), noting), Some(0));
    assert_eq!(asking_ssh(&way()[1..], process(80), noting), Some(0));

    let a_shell_between = |_: &[ProcessId], _: ProcessId| false;
    for login in [80, 70, 60] {
        assert_eq!(asking_ssh(&way(), process(login), a_shell_between), None);
    }
}
