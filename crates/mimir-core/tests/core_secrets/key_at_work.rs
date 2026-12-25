//! What a request at the hardware key meets.

use super::*;

#[tokio::test]
async fn a_request_at_the_key_while_another_waits_for_a_touch_is_busy_at_once() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let (password, way) = set_up_with_key(&core).await;
    lock(&core).await;
    let sent = key.pins().len();

    // The first request is at the key, and the key waits for a finger.
    key.waits_for_a_finger();
    let first = core.send(unlock_with(&way, PIN, false));
    timeout(PATIENCE, async {
        while !key.is_waiting() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the key is asked");

    // Whatever else would send a PIN now is turned away at once. Its PIN
    // is not kept for later: nothing is sent behind the user's back when
    // the key is free again.
    for request in [
        unlock_with(&way, PIN, false),
        add(by_master(), "Second key", PIN, false),
        remove(by_key(&way, PIN), &password),
        delete(by_key(&way, PIN), "vault"),
    ] {
        let busy = ask(&core, request).await;
        assert!(is_error(&busy, ErrorCode::Busy), "{busy:?}");
    }
    assert!(key.is_waiting(), "the first request is not at the key");
    assert_eq!(key.pins().len(), sent + 1);
    // What does not need the key is answered meanwhile: the core does not
    // wait with the key.
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);
    assert_eq!(ways(&core).await.len(), 2);
    // The question about the key carries no PIN. It waits its turn and is
    // answered when the key is free.
    let status = core.send(Request::HardwareKey {});

    key.touch();
    let answer = timeout(PATIENCE, first).await.expect("an answer in time");
    assert!(opened(&answer), "{answer:?}");
    assert_eq!(
        timeout(PATIENCE, status).await.expect("an answer in time"),
        Response::HardwareKey {
            status: ready(FULL, KeySends::Freely),
        }
    );
    // One PIN reached the key: that of the request that was there first.
    assert_eq!(key.pins().len(), sent + 1);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn unlocking_with_a_key_is_held_or_refused_as_the_guard_and_the_key_say() {
    let directory = tempfile::tempdir().unwrap();
    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    let (_, way) = set_up_with_key(&core).await;
    lock(&core).await;
    let sent = key.pins().len();

    // What cannot be a PIN, even with the user's yes.
    assert_eq!(
        ask(&core, unlock_with(&way, "123", true)).await,
        key_held(KeyHeld::NotAPin, None)
    );
    // Few tries and no yes.
    key.another_program_leaves(ASK_BELOW - 1);
    assert_eq!(
        ask(&core, unlock_with(&way, PIN, false)).await,
        key_held(KeyHeld::Unconfirmed, Some(ASK_BELOW - 1))
    );
    // The reserve.
    key.another_program_leaves(RESERVE);
    assert_eq!(
        ask(&core, unlock_with(&way, PIN, true)).await,
        key_held(KeyHeld::Reserve, Some(RESERVE))
    );
    // No key is plugged in: its count cannot be read, and nothing is
    // risked blind.
    key.another_program_leaves(FULL);
    key.unplug();
    assert_eq!(
        ask(&core, unlock_with(&way, PIN, true)).await,
        key_held(KeyHeld::TriesUnknown, None)
    );
    key.plug();
    // Nothing was sent for any of these.
    assert_eq!(key.pins().len(), sent);

    // The key refuses: nobody touches it, and then in words of its own.
    // Those words are not passed to the window.
    key.says_to_the_next_right_pins(&[
        Some(KeyError::NotTouched),
        Some(KeyError::Other(WORDS_OF_THE_KEY.to_owned())),
    ]);
    assert_eq!(
        ask(&core, unlock_with(&way, PIN, false)).await,
        key_refused(KeyRefusal::NotTouched, Some(FULL))
    );
    let other = ask(&core, unlock_with(&way, PIN, false)).await;
    assert_eq!(other, key_refused(KeyRefusal::Other, Some(FULL)));
    assert!(!format!("{other:?}").contains(WORDS_OF_THE_KEY));
    // The vault stayed locked through all of it.
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);

    // With few tries and the user's yes it opens, and the key has all its
    // tries again.
    key.another_program_leaves(ASK_BELOW - 1);
    let answer = ask(&core, unlock_with(&way, PIN, true)).await;
    assert!(opened(&answer), "{answer:?}");
    assert_eq!(key.left(), FULL);
    timeout(PATIENCE, core.stop()).await.unwrap();
}

#[tokio::test]
async fn the_hardware_key_says_what_a_pin_would_meet_right_now() {
    let directory = tempfile::tempdir().unwrap();
    // A run that cannot talk to hardware keys says so, and that is a
    // state and no error. Whatever needs a key is refused in such a run.
    let bare = start(
        &directory.path().join("data"),
        Some(&directory.path().join("vault")),
    );
    assert_eq!(key_status(&bare).await, KeyStatus::Unavailable);
    assert_eq!(ask(&bare, set_up()).await, Response::Done);
    for request in [
        add(by_master(), "Desk key", PIN, false),
        delete(by_key("0000000000000000", PIN), "vault"),
    ] {
        let refused = ask(&bare, request).await;
        assert!(is_error(&refused, ErrorCode::Unavailable), "{refused:?}");
    }
    timeout(PATIENCE, bare.stop()).await.unwrap();

    let key = StandIn::new(7);
    let core = start_with_key(directory.path(), &key);
    assert_eq!(key_status(&core).await, ready(FULL, KeySends::Freely));
    // What a PIN would meet, by the tries other programs left.
    for (left, sends) in [
        (ASK_BELOW, KeySends::Freely),
        (ASK_BELOW - 1, KeySends::AfterYes),
        (RESERVE + 1, KeySends::AfterYes),
        (RESERVE, KeySends::NotReserve),
        (1, KeySends::NotReserve),
        (0, KeySends::NotReserve),
    ] {
        key.another_program_leaves(left);
        assert_eq!(key_status(&core).await, ready(left, sends), "{left}");
    }
    key.another_program_leaves(FULL);
    // No key is plugged in.
    key.unplug();
    assert_eq!(key_status(&core).await, KeyStatus::NoKey);
    key.plug();
    // A key that does not say its count, and one that claims a count no
    // key has.
    key.says_nothing_of_its_count(true);
    assert_eq!(key_status(&core).await, KeyStatus::NotSupported);
    key.says_nothing_of_its_count(false);
    key.claims_tries(Some(FULL + 1));
    assert_eq!(key_status(&core).await, KeyStatus::NotSupported);
    key.claims_tries(None);
    // Asking sent no PIN and cost no try.
    assert_eq!(key.pins(), Vec::<Vec<u8>>::new());
    assert_eq!(key.left(), FULL);

    // The key becomes a way in, and then the user gets its PIN wrong
    // twice in this run.
    let open = Request::UnlockVault {
        master: text(MASTER),
    };
    assert_eq!(ask(&core, open.clone()).await, Response::Done);
    let way = add_the_key(&core).await;
    lock(&core).await;
    assert_eq!(
        ask(&core, unlock_with(&way, WRONG_PIN, false)).await,
        key_refused(KeyRefusal::WrongPin, Some(FULL - 1))
    );
    assert_eq!(key_status(&core).await, ready(FULL - 1, KeySends::Freely));
    assert_eq!(
        ask(&core, unlock_with(&way, ALSO_WRONG_PIN, false)).await,
        key_refused(KeyRefusal::WrongPin, Some(FULL - 2))
    );
    // The key has six tries, and this run sends it no PIN any more.
    assert_eq!(
        key_status(&core).await,
        ready(FULL - 2, KeySends::NotThisRun)
    );
    // That is what a PIN meets: not even the right one is sent.
    let sent = key.pins().len();
    assert_eq!(
        ask(&core, unlock_with(&way, PIN, true)).await,
        key_held(KeyHeld::RunLimit, None)
    );
    assert_eq!(key.pins().len(), sent);
    assert_eq!(vault(&core).await.0, VaultStatus::Locked);
    // The right PIN from another program gives the key its tries back,
    // and the run nothing.
    key.another_program_leaves(FULL);
    assert_eq!(key_status(&core).await, ready(FULL, KeySends::NotThisRun));
    // The vault never hangs on the key alone: the master password opens.
    assert_eq!(ask(&core, open).await, Response::Done);
    timeout(PATIENCE, core.stop()).await.unwrap();

    // The next run counts anew.
    let core = start_with_key(directory.path(), &key);
    assert_eq!(key_status(&core).await, ready(FULL, KeySends::Freely));
    let answer = ask(&core, unlock_with(&way, PIN, false)).await;
    assert!(opened(&answer), "{answer:?}");
    timeout(PATIENCE, core.stop()).await.unwrap();
}
