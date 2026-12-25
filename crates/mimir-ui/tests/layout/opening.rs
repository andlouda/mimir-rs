//! Where and how large the window opens.

use super::*;

#[test]
fn with_nothing_remembered_the_window_opens_at_its_first_size_where_the_system_puts_it() {
    assert_eq!(
        WindowPlace::default().opening(Fixed::default(), &one_screen(), true),
        Opening {
            width: DEFAULT_WINDOW.0,
            height: DEFAULT_WINDOW.1,
            state: WindowState::Windowed,
            position: None,
        }
    );
}

#[test]
fn the_window_opens_as_large_as_it_was_in_the_state_it_was_in_where_it_was() {
    for state in [
        WindowState::Windowed,
        WindowState::Maximized,
        WindowState::Fullscreen,
    ] {
        let remembered = WindowPlace { state, ..place() };

        // Maximised or fullscreen, the size and the position are the ones
        // the window comes back to when it is neither any more.
        assert_eq!(
            remembered.opening(Fixed::default(), &one_screen(), true),
            Opening {
                width: 1280.,
                height: 800.,
                state,
                position: Some((120., 80.)),
            }
        );
    }
}

#[test]
fn the_position_is_used_only_where_the_window_system_takes_one() {
    // Under Wayland a program does not say where its window goes. A
    // position in the file (written under X11) is not handed on there.
    assert_eq!(
        place().opening(Fixed::default(), &one_screen(), false),
        Opening {
            width: 1280.,
            height: 800.,
            state: WindowState::Windowed,
            position: None,
        }
    );
}

#[test]
fn a_size_out_of_range_is_brought_into_the_range_of_the_display() {
    let screens = one_screen();
    let opened = |width: f32, height: f32| {
        let remembered = WindowPlace {
            width: Some(width),
            height: Some(height),
            ..WindowPlace::default()
        };
        let opening = remembered.opening(Fixed::default(), &screens, true);
        (opening.width, opening.height)
    };

    // Larger than the display (it was a larger one last time): as large as
    // the display, each side for itself.
    assert_eq!(opened(2560., 800.), (1920., 800.));
    assert_eq!(opened(1280., 1440.), (1280., 1080.));
    assert_eq!(opened(5000., 5000.), (1920., 1080.));
    // Smaller than a window that is of any use.
    assert_eq!(opened(40., 800.), (MIN_WINDOW.0, 800.));
    assert_eq!(opened(1280., 1.), (1280., MIN_WINDOW.1));
    // In range, the ends of the range included: as it was.
    assert_eq!(opened(1920., 1080.), (1920., 1080.));
    assert_eq!(opened(MIN_WINDOW.0, MIN_WINDOW.1), MIN_WINDOW);
    assert_eq!(opened(1000.5, 650.25), (1000.5, 650.25));
}

#[test]
fn a_maximised_window_comes_back_to_a_size_the_display_has_room_for() {
    let remembered = WindowPlace {
        width: Some(4000.),
        height: Some(3000.),
        state: WindowState::Maximized,
        position: None,
    };

    assert_eq!(
        remembered.opening(Fixed::default(), &one_screen(), true),
        Opening {
            width: 1920.,
            height: 1080.,
            state: WindowState::Maximized,
            position: None,
        }
    );
}

#[test]
fn among_several_displays_the_largest_bounds_the_size() {
    let screens = [
        Screen {
            x: 0.,
            y: 0.,
            width: 1280.,
            height: 1024.,
        },
        Screen {
            x: 1280.,
            y: 0.,
            width: 2560.,
            height: 720.,
        },
    ];
    let remembered = WindowPlace {
        width: Some(3000.),
        height: Some(3000.),
        ..WindowPlace::default()
    };

    // Which display the window comes to is the choice of the window
    // system. No display is wider or higher than this.
    let opening = remembered.opening(Fixed::default(), &screens, false);

    assert_eq!((opening.width, opening.height), (2560., 1024.));
}

#[test]
fn a_display_smaller_than_the_smallest_window_has_the_last_word() {
    let small = [Screen {
        x: 0.,
        y: 0.,
        width: 300.,
        height: 200.,
    }];
    let tiny = WindowPlace {
        width: Some(40.),
        height: Some(40.),
        ..WindowPlace::default()
    };

    for remembered in [tiny, WindowPlace::default()] {
        let opening = remembered.opening(Fixed::default(), &small, true);

        assert_eq!((opening.width, opening.height), (300., 200.));
    }
}

#[test]
fn without_a_display_the_size_is_held_to_what_a_window_can_have() {
    let remembered = WindowPlace {
        width: Some(5000.),
        height: Some(40.),
        ..WindowPlace::default()
    };
    // A display that says nonsense about itself is no display.
    let nonsense = [
        Screen {
            x: 0.,
            y: 0.,
            width: 0.,
            height: 1080.,
        },
        Screen {
            x: 0.,
            y: 0.,
            width: 1920.,
            height: f32::NAN,
        },
        Screen {
            x: f32::INFINITY,
            y: 0.,
            width: 1920.,
            height: 1080.,
        },
        Screen {
            x: 0.,
            y: 0.,
            width: -1920.,
            height: -1080.,
        },
    ];

    let none: [Screen; 0] = [];

    for screens in [&none[..], &nonsense[..]] {
        let opening = remembered.opening(Fixed::default(), screens, true);

        assert_eq!((opening.width, opening.height), (5000., MIN_WINDOW.1));
    }
}

#[test]
fn a_position_no_display_shows_is_dropped_and_the_size_is_kept() {
    let screens = one_screen();
    let opened_at = |x: f32, y: f32| {
        let remembered = WindowPlace {
            position: Some((x, y)),
            ..place()
        };
        remembered.opening(Fixed::default(), &screens, true)
    };

    // On the display, also with a part of the window beyond an edge of it.
    for (x, y) in [(0., 0.), (120., 80.), (-600., 200.), (1700., 900.)] {
        assert_eq!(opened_at(x, y).position, Some((x, y)), "{x},{y}");
    }
    // Where a display was and is gone, or with so little on the display
    // that nobody sees the window or can take hold of it: at the right, at
    // the left, above, below, far away.
    for (x, y) in [
        (2000., 80.),
        (1900., 80.),
        (-1250., 80.),
        (120., -40.),
        (120., 1050.),
        (120., 5000.),
        (-9000., -9000.),
    ] {
        let opening = opened_at(x, y);

        assert_eq!(opening.position, None, "{x},{y}");
        // The window system then puts the window where it likes, as large
        // as it was.
        assert_eq!((opening.width, opening.height), (1280., 800.), "{x},{y}");
    }
}

#[test]
fn a_second_display_shows_what_the_first_does_not() {
    let both = [
        Screen {
            x: 0.,
            y: 0.,
            width: 1920.,
            height: 1080.,
        },
        Screen {
            x: 1920.,
            y: 0.,
            width: 1920.,
            height: 1080.,
        },
    ];
    let on_the_second = WindowPlace {
        position: Some((2000., 80.)),
        ..place()
    };

    let with_both = on_the_second.opening(Fixed::default(), &both, true);
    // The second display has been taken away since.
    let with_one = on_the_second.opening(Fixed::default(), &both[..1], true);

    assert_eq!(with_both.position, Some((2000., 80.)));
    assert_eq!(with_one.position, None);
}

#[test]
fn where_no_display_is_known_no_position_is_used() {
    // Nothing says that anybody would see the window there.
    assert_eq!(place().opening(Fixed::default(), &[], true).position, None);
}

#[test]
fn numbers_no_window_can_have_are_not_used_wherever_they_come_from() {
    // A place that never was in a file is checked like one that was.
    for nonsense in [
        0.,
        -5.,
        0.5,
        1e9,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ] {
        let wide = WindowPlace {
            width: Some(nonsense),
            ..place()
        };
        let high = WindowPlace {
            height: Some(nonsense),
            ..place()
        };

        let wide = wide.opening(Fixed::default(), &one_screen(), true);
        let high = high.opening(Fixed::default(), &one_screen(), true);

        // The side that is nonsense is as at the first start; the other
        // side and the position are as remembered.
        assert_eq!((wide.width, wide.height), (DEFAULT_WINDOW.0, 800.));
        assert_eq!((high.width, high.height), (1280., DEFAULT_WINDOW.1));
        assert_eq!(wide.position, Some((120., 80.)), "{nonsense}");
        assert_eq!(high.position, Some((120., 80.)), "{nonsense}");
    }
    for nonsense in [1e9, -1e9, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for position in [(nonsense, 80.), (120., nonsense)] {
            let remembered = WindowPlace {
                position: Some(position),
                ..place()
            };

            let opening = remembered.opening(Fixed::default(), &one_screen(), true);

            assert_eq!(opening.position, None, "{position:?}");
            assert_eq!((opening.width, opening.height), (1280., 800.));
        }
    }
}

#[test]
fn what_a_test_fixes_wins_over_what_is_remembered() {
    let remembered = WindowPlace {
        state: WindowState::Maximized,
        ..place()
    };

    // The size: as the test says it, and not maximised, or the window
    // would not have that size.
    let sized = Fixed {
        size: Some((640, 400)),
        position: None,
    };
    assert_eq!(
        remembered.opening(sized, &one_screen(), true),
        Opening {
            width: 640.,
            height: 400.,
            state: WindowState::Windowed,
            position: Some((120., 80.)),
        }
    );
    // The position: handed on whatever the window system does with it, as
    // it was before anything was remembered.
    let placed = Fixed {
        size: None,
        position: Some((0, 260)),
    };
    assert_eq!(
        remembered.opening(placed, &one_screen(), false),
        Opening {
            width: 1280.,
            height: 800.,
            state: WindowState::Maximized,
            position: Some((0., 260.)),
        }
    );
    // Both, taken as they are said: a test may want a window larger than
    // the display, smaller than is of use, or beyond the display.
    let both = Fixed {
        size: Some((3000, 100)),
        position: Some((5000, 5000)),
    };
    assert_eq!(
        remembered.opening(both, &one_screen(), true),
        Opening {
            width: 3000.,
            height: 100.,
            state: WindowState::Windowed,
            position: Some((5000., 5000.)),
        }
    );
}
