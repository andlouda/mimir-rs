//! What is remembered of the window as it was last seen.

use super::*;

#[test]
fn the_window_is_remembered_as_it_was_last_seen() {
    let as_seen = WindowPlace {
        width: Some(900.),
        height: Some(600.),
        state: WindowState::Windowed,
        position: Some((40., 30.)),
    };

    assert_eq!(place().seen(seen(), Fixed::default()), as_seen);
    // Also when nothing was remembered before.
    assert_eq!(
        WindowPlace::default().seen(seen(), Fixed::default()),
        as_seen
    );
}

#[test]
fn a_maximised_window_keeps_the_size_and_the_place_it_comes_back_to() {
    for state in [WindowState::Maximized, WindowState::Fullscreen] {
        // The window fills the display now. What it says of its size is the
        // size of the display, not the one to open with next time.
        let filling = Seen {
            state,
            width: 1920.,
            height: 1080.,
            position: Some((0., 0.)),
            ..seen()
        };

        let remembered = place().seen(filling, Fixed::default());

        assert_eq!(remembered, WindowPlace { state, ..place() });
        // Back to the ordinary state, it is seen as it is again.
        assert_eq!(
            remembered.seen(seen(), Fixed::default()),
            WindowPlace {
                width: Some(900.),
                height: Some(600.),
                state: WindowState::Windowed,
                position: Some((40., 30.)),
            }
        );
    }
}

#[test]
fn where_the_system_does_not_say_where_the_window_is_no_position_is_remembered() {
    // Wayland: nobody knows where the window is now. The place an X11
    // session left in the file is not the place of this window.
    let unplaced = Seen {
        position: None,
        ..seen()
    };

    assert_eq!(
        place().seen(unplaced, Fixed::default()),
        WindowPlace {
            width: Some(900.),
            height: Some(600.),
            state: WindowState::Windowed,
            position: None,
        }
    );
}

#[test]
fn a_window_that_is_not_shown_says_nothing_about_its_place() {
    // A maximised window that was put away says under X11 that it is not
    // maximised, and still has the size of the display.
    let put_away = Seen {
        shown: false,
        state: WindowState::Windowed,
        width: 1920.,
        height: 1080.,
        position: Some((0., 0.)),
    };
    let remembered = WindowPlace {
        state: WindowState::Maximized,
        ..place()
    };

    assert_eq!(remembered.seen(put_away, Fixed::default()), remembered);
}

#[test]
fn what_the_window_says_is_checked_like_what_a_file_says() {
    // A window may say nonsense about itself, before the window system has
    // given it its size for instance. Each number stands for itself.
    let no_size = Seen {
        width: 0.,
        height: f32::NAN,
        ..seen()
    };
    assert_eq!(
        place().seen(no_size, Fixed::default()),
        WindowPlace {
            position: Some((40., 30.)),
            ..place()
        }
    );
    let half_a_size = Seen {
        height: -1.,
        ..seen()
    };
    assert_eq!(
        place().seen(half_a_size, Fixed::default()),
        WindowPlace {
            width: Some(900.),
            height: Some(800.),
            state: WindowState::Windowed,
            position: Some((40., 30.)),
        }
    );
    for nowhere in [(f32::NAN, 30.), (40., f32::INFINITY), (1e9, 30.)] {
        let misplaced = Seen {
            position: Some(nowhere),
            ..seen()
        };

        // A place that is none is not remembered, and the old one is not
        // where the window is.
        assert_eq!(
            place().seen(misplaced, Fixed::default()).position,
            None,
            "{nowhere:?}"
        );
    }
}

#[test]
fn what_a_test_fixes_is_not_remembered_as_the_users() {
    let users = WindowPlace {
        state: WindowState::Maximized,
        ..place()
    };

    // A fixed size: neither it nor the state it forces is the user's.
    let sized = Fixed {
        size: Some((640, 400)),
        position: None,
    };
    let seen_sized = Seen {
        width: 640.,
        height: 400.,
        ..seen()
    };
    assert_eq!(
        users.seen(seen_sized, sized),
        WindowPlace {
            position: Some((40., 30.)),
            ..users
        }
    );
    // A fixed position: the size and the state are the user's still.
    let placed = Fixed {
        size: None,
        position: Some((0, 260)),
    };
    let seen_placed = Seen {
        position: Some((0., 260.)),
        ..seen()
    };
    assert_eq!(
        users.seen(seen_placed, placed),
        WindowPlace {
            width: Some(900.),
            height: Some(600.),
            state: WindowState::Windowed,
            position: Some((120., 80.)),
        }
    );
    // Both: nothing about the window is the user's in this run.
    let both = Fixed {
        size: Some((640, 400)),
        position: Some((0, 260)),
    };
    assert_eq!(users.seen(seen(), both), users);
}

#[test]
fn a_run_with_the_switches_of_a_test_leaves_the_users_window_in_the_file_as_it_was() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    kept().save(&path).unwrap();
    let (users, _) = Kept::load(&path);
    let fixed = Fixed {
        size: Some((640, 400)),
        position: Some((0, 260)),
    };

    // The run opens its window as the test says ...
    let opening = users.window.opening(fixed, &one_screen(), true);
    assert_eq!(
        opening,
        Opening {
            width: 640.,
            height: 400.,
            state: WindowState::Windowed,
            position: Some((0., 260.)),
        }
    );
    // ... sees it like that, and writes what it keeps.
    let as_opened = Seen {
        shown: true,
        state: opening.state,
        width: opening.width,
        height: opening.height,
        position: opening.position,
    };
    let after = Kept {
        window: users.window.seen(as_opened, fixed),
        ..users
    };
    after.save(&path).unwrap();

    assert_eq!(Kept::load(&path), (kept(), None));
}
